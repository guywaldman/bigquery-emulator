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
    #[cfg(feature = "rest")]
    #[arg(long, default_value_t = 9050)]
    port: u16,
    #[cfg(feature = "grpc")]
    #[arg(long, default_value_t = 9060)]
    grpc_port: u16,
    /// Persist tables and datasets in this DuckDB file.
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

#[tokio::main]
async fn main() -> Result {
    let args = Args::parse();
    if !cfg!(any(feature = "rest", feature = "grpc")) {
        return Err("enable at least one of the rest or grpc features".into());
    }
    #[cfg(any(feature = "rest", feature = "grpc"))]
    let token = match std::env::var("BQ_EMULATOR_TOKEN") {
        Ok(value) if !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic()) => {
            Some(std::sync::Arc::<str>::from(value))
        }
        Err(std::env::VarError::NotPresent) => None,
        _ => return Err("BQ_EMULATOR_TOKEN must contain visible ASCII characters".into()),
    };
    let engine = Engine::open(args.database.as_deref())?;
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
        let listener = TcpListener::bind((args.host, args.port)).await?;
        eprintln!("REST http://{}", listener.local_addr()?);
        axum::serve(listener, app)
    };
    #[cfg(feature = "grpc")]
    let grpc = {
        let listener = TcpListener::bind((args.host, args.grpc_port)).await?;
        eprintln!("Storage gRPC {}", listener.local_addr()?);
        bq_storage::serve(listener, engine, token)
    };
    #[cfg(not(feature = "rest"))]
    let rest = std::future::pending::<Result>();
    #[cfg(not(feature = "grpc"))]
    let grpc = std::future::pending::<Result>();
    tokio::select! {
        result = rest => result?,
        result = grpc => result?,
        result = tokio::signal::ctrl_c() => result?,
    }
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
