use std::{net::IpAddr, path::PathBuf};

use bq_engine::Engine;
use clap::Parser;
#[cfg(any(feature = "rest", feature = "grpc"))]
use tokio::net::TcpListener;

#[derive(Parser)]
#[command(version, about = "Local BigQuery emulator")]
struct Args {
    #[arg(long, default_value = "127.0.0.1")]
    host: IpAddr,
    /// Override RUST_LOG with a log level: error, warn, info, debug, or trace.
    #[arg(long, value_parser = ["error", "warn", "info", "debug", "trace"])]
    log_level: Option<String>,
    #[cfg(feature = "rest")]
    #[arg(long, default_value_t = 9050)]
    port: u16,
    #[cfg(feature = "grpc")]
    #[arg(long, default_value_t = 9060)]
    grpc_port: u16,
    /// Persist tables and datasets in this file.
    #[arg(long)]
    database: Option<PathBuf>,
    /// Map gs://bucket/object to this directory under bucket/object.
    #[cfg(feature = "rest")]
    #[arg(long, default_value = "exports")]
    export_dir: PathBuf,
    /// Read and write gs:// objects through a local GCS endpoint.
    #[cfg(feature = "gcs")]
    #[arg(long, env = "STORAGE_EMULATOR_HOST")]
    storage_emulator_host: Option<String>,
}

type Result = std::result::Result<(), Box<dyn std::error::Error + Send + Sync>>;

fn main() {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(4 * 1024 * 1024)
        .build()
        .expect("unable to start runtime")
        .block_on(run_main());
}

async fn run_main() {
    let args = Args::parse();
    if init_logging(args.log_level.as_deref()).is_err() {
        eprintln!("invalid logging configuration");
        std::process::exit(1);
    }
    if let Err(reason) = run(args).await {
        tracing::error!(reason, "server terminated");
        std::process::exit(1);
    }
}

async fn run(args: Args) -> std::result::Result<(), &'static str> {
    if !cfg!(any(feature = "rest", feature = "grpc")) {
        return Err("enable at least one of the rest or grpc features");
    }
    #[cfg(any(feature = "rest", feature = "grpc"))]
    let token = match std::env::var("BQ_EMULATOR_TOKEN") {
        Ok(value) if !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic()) => {
            Some(std::sync::Arc::<str>::from(value))
        }
        Err(std::env::VarError::NotPresent) => None,
        _ => return Err("BQ_EMULATOR_TOKEN must contain visible ASCII characters"),
    };
    let engine = Engine::open(args.database.as_deref()).map_err(|error| match error {
        bq_engine::Error::Initialization(reason) => reason,
        _ => "unable to open database or initialize SQL functions",
    })?;
    #[cfg(not(any(feature = "rest", feature = "grpc")))]
    let _ = engine;
    #[cfg(feature = "rest")]
    let rest = {
        #[cfg(feature = "gcs")]
        let endpoint = args.storage_emulator_host;
        #[cfg(not(feature = "gcs"))]
        let endpoint = None;
        let exports = bq_export::Destinations::new(args.export_dir, endpoint);
        let app = bq_rest::router(engine.clone(), exports);
        let app = if let Some(token) = token.clone() {
            app.layer(axum::middleware::from_fn_with_state(token, authorize))
        } else {
            app
        };
        let listener = TcpListener::bind((args.host, args.port))
            .await
            .map_err(|_| "unable to bind REST listener")?;
        if tracing::enabled!(tracing::Level::INFO) {
            eprintln!(
                "REST http://{}",
                listener
                    .local_addr()
                    .map_err(|_| "unable to read REST listener address")?
            );
        }
        axum::serve(listener, app)
    };
    #[cfg(feature = "grpc")]
    let grpc = {
        let listener = TcpListener::bind((args.host, args.grpc_port))
            .await
            .map_err(|_| "unable to bind Storage gRPC listener")?;
        if tracing::enabled!(tracing::Level::INFO) {
            eprintln!(
                "Storage gRPC {}",
                listener
                    .local_addr()
                    .map_err(|_| "unable to read Storage gRPC listener address")?
            );
        }
        bq_storage::serve(listener, engine, token)
    };
    #[cfg(not(feature = "rest"))]
    let rest = std::future::pending::<Result>();
    #[cfg(not(feature = "grpc"))]
    let grpc = std::future::pending::<Result>();
    tokio::select! {
        result = rest => result.map_err(|_| "REST listener failed")?,
        result = grpc => result.map_err(|_| "Storage gRPC listener failed")?,
        result = tokio::signal::ctrl_c() => result.map_err(|_| "shutdown signal handler failed")?,
    }
    tracing::info!("shutdown complete");
    Ok(())
}

fn init_logging(level: Option<&str>) -> Result {
    use std::sync::atomic::{AtomicU64, Ordering};
    let configured = level
        .map(str::to_owned)
        .or_else(|| std::env::var("RUST_LOG").ok())
        .unwrap_or_else(|| "info".into());
    let filter = if ["error", "warn", "info", "debug", "trace", "off"]
        .contains(&configured.as_str())
    {
        format!(
            "off,bigquery_emulator={configured},bq_rest={configured},bq_storage={configured},bq_engine={configured}"
        )
    } else {
        format!(
            "off,bigquery_emulator=info,bq_rest=info,bq_storage=info,bq_engine=info,{configured}"
        )
    };
    let filter = tracing_subscriber::EnvFilter::try_new(filter)?;
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_target(false)
        .with_level(true)
        .without_time()
        .with_writer(std::io::stderr)
        .init();
    static NEXT_PANIC: AtomicU64 = AtomicU64::new(1);
    std::panic::set_hook(Box::new(|info| {
        let id = NEXT_PANIC.fetch_add(1, Ordering::Relaxed);
        tracing::error!(panic_id = id, "unexpected panic");
        if std::env::var_os("RUST_BACKTRACE").is_some_and(|value| value != "0") {
            tracing::debug!(panic_id = id, location = ?info.location(), backtrace = %std::backtrace::Backtrace::force_capture(), "panic diagnostics");
        }
    }));
    Ok(())
}

#[cfg(feature = "rest")]
async fn authorize(
    axum::extract::State(token): axum::extract::State<std::sync::Arc<str>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::{
        http::{StatusCode, header},
        response::IntoResponse,
    };
    let auth = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if bq_api::accepts_bearer(&token, auth) {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [
                (header::WWW_AUTHENTICATE, "Bearer"),
                (header::CONTENT_TYPE, "application/json"),
            ],
            r#"{"error":{"code":401,"message":"Missing or invalid bearer token","errors":[{"reason":"authError","message":"Missing or invalid bearer token"}]}}"#,
        )
            .into_response()
    }
}
