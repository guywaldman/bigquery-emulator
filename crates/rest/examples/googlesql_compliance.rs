use std::{net::SocketAddr, path::PathBuf};

fn main() {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(4 * 1024 * 1024)
        .build()
        .expect("unable to start runtime")
        .block_on(run_main());
}

async fn run_main() {
    if let Ok(filter) = tracing_subscriber::EnvFilter::try_from_default_env() {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .init();
    }
    let mut port = 0;
    let mut export_dir = PathBuf::from(".");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => port = args.next().unwrap().parse().unwrap(),
            "--export-dir" => export_dir = args.next().unwrap().into(),
            "--grpc-port" | "--log-level" => {
                args.next().unwrap();
            }
            _ => panic!("unknown argument"),
        }
    }
    let engine = bq_engine::Engine::open(None).unwrap();
    let app = bq_rest::googlesql_router(engine, bq_export::Destinations::new(export_dir, None));
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))
        .await
        .unwrap();
    eprintln!("GOOGLESQL_NULL_ARRAYS=1");
    eprintln!("GOOGLESQL_UINT64_PARAMETERS=1");
    eprintln!("GOOGLESQL_FLOAT32_PARAMETERS=1");
    eprintln!("REST http://{}", listener.local_addr().unwrap());
    axum::serve(listener, app).await.unwrap();
}
