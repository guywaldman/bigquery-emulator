use std::{net::SocketAddr, path::PathBuf};

#[tokio::main]
async fn main() {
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
