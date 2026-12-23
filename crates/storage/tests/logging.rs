use bq_api::google::cloud::bigquery::storage::v1 as api;
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);
impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl<'a> MakeWriter<'a> for Capture {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn logs_safe_request_status() {
    let capture = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(capture.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(bq_storage::serve(
        listener,
        bq_engine::Engine::open(None).unwrap(),
        None,
    ));
    let mut client = api::big_query_read_client::BigQueryReadClient::connect(address)
        .await
        .unwrap();
    let error = client
        .read_rows(api::ReadRowsRequest {
            read_stream: "sensitive-stream-name".into(),
            offset: -1,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    assert_eq!(error.message(), "negative offset");
    server.abort();
    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("operation=\"read_rows\""), "{text}");
    assert!(text.contains("InvalidArgument"), "{text}");
    assert!(text.contains("elapsed_ms="), "{text}");
    assert!(text.contains("request_id="), "{text}");
    assert!(!text.contains("sensitive-stream-name"), "{text}");
    assert!(!text.contains("negative offset"), "{text}");
}
