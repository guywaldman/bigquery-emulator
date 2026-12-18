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
    /// Send exports to this GCS emulator instead of the local directory.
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
        let listener = TcpListener::bind((args.host, args.port)).await?;
        eprintln!("REST http://{}", listener.local_addr()?);
        axum::serve(listener, app)
    };
    #[cfg(feature = "grpc")]
    let grpc = {
        let listener = TcpListener::bind((args.host, args.grpc_port)).await?;
        eprintln!("Storage gRPC {}", listener.local_addr()?);
        bq_storage::serve(listener, engine)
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
