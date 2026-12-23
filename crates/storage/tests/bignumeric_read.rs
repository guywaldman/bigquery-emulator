use arrow_array::{Array, Decimal256Array};
use bq_api::google::cloud::bigquery::storage::v1 as api;
use serde_json::json;

#[tokio::test]
async fn storage_arrow_bignumeric_schema_and_rows() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"BIGNUMERIC"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"n":"-1.25"}), json!({"n":null})])
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"empty"},"schema":{"fields":[{"name":"n","type":"BIGNUMERIC"}]}})).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(bq_storage::serve(listener, engine, None));
    let mut read = api::big_query_read_client::BigQueryReadClient::connect(endpoint)
        .await
        .unwrap();
    let session = read
        .create_read_session(api::CreateReadSessionRequest {
            parent: "projects/p".into(),
            read_session: Some(api::ReadSession {
                table: "projects/p/datasets/d/tables/t".into(),
                data_format: api::DataFormat::Arrow as i32,
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    let mut bytes = match session.schema.unwrap() {
        api::read_session::Schema::ArrowSchema(s) => s.serialized_schema,
        _ => panic!(),
    };
    let mut stream = read
        .read_rows(api::ReadRowsRequest {
            read_stream: session.streams[0].name.clone(),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    let response = stream.message().await.unwrap().unwrap();
    match response.rows.unwrap() {
        api::read_rows_response::Rows::ArrowRecordBatch(b) => {
            bytes.extend(b.serialized_record_batch)
        }
        _ => panic!(),
    };
    bytes.extend([255, 255, 255, 255, 0, 0, 0, 0]);
    let mut reader =
        arrow_ipc::reader::StreamReader::try_new(std::io::Cursor::new(bytes), None).unwrap();
    let batch = reader.next().unwrap().unwrap();
    let values = batch
        .column(0)
        .as_any()
        .downcast_ref::<Decimal256Array>()
        .unwrap();
    assert_eq!(
        values.value(0).to_string(),
        "-125000000000000000000000000000000000000"
    );
    assert!(values.is_null(1));
    let empty = read
        .create_read_session(api::CreateReadSessionRequest {
            parent: "projects/p".into(),
            read_session: Some(api::ReadSession {
                table: "projects/p/datasets/d/tables/empty".into(),
                data_format: api::DataFormat::Arrow as i32,
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    let mut empty_schema = match empty.schema.unwrap() {
        api::read_session::Schema::ArrowSchema(s) => s.serialized_schema,
        _ => panic!(),
    };
    empty_schema.extend([255, 255, 255, 255, 0, 0, 0, 0]);
    let reader =
        arrow_ipc::reader::StreamReader::try_new(std::io::Cursor::new(empty_schema), None).unwrap();
    assert_eq!(
        format!("{:?}", reader.schema().field(0).data_type()),
        "Decimal256(76, 38)"
    );
    task.abort();
}

#[tokio::test]
async fn storage_arrow_exposes_geography_and_datetime_extensions() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let fields = if cfg!(feature = "geo") {
        json!([{"name":"g","type":"GEOGRAPHY"},{"name":"d","type":"DATETIME"}])
    } else {
        json!([{"name":"d","type":"DATETIME"}])
    };
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"t"},"schema":{"fields":fields}}),
        )
        .unwrap();
    engine
        .insert(
            "p",
            "d",
            "t",
            &[if cfg!(feature = "geo") {
                json!({"g":"POINT (0 0)","d":"2021-09-06T09:57:26"})
            } else {
                json!({"d":"2021-09-06T09:57:26"})
            }],
        )
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(bq_storage::serve(listener, engine, None));
    let mut read = api::big_query_read_client::BigQueryReadClient::connect(endpoint)
        .await
        .unwrap();
    let session = read
        .create_read_session(api::CreateReadSessionRequest {
            parent: "projects/p".into(),
            read_session: Some(api::ReadSession {
                table: "projects/p/datasets/d/tables/t".into(),
                data_format: api::DataFormat::Arrow as i32,
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    let mut bytes = match session.schema.unwrap() {
        api::read_session::Schema::ArrowSchema(s) => s.serialized_schema,
        _ => panic!(),
    };
    bytes.extend([255, 255, 255, 255, 0, 0, 0, 0]);
    let reader =
        arrow_ipc::reader::StreamReader::try_new(std::io::Cursor::new(bytes), None).unwrap();
    let schema = reader.schema();
    if cfg!(feature = "geo") {
        assert_eq!(
            schema
                .field(0)
                .metadata()
                .get("ARROW:extension:name")
                .map(String::as_str),
            Some("google:sqlType:geography")
        );
        assert_eq!(
            schema
                .field(0)
                .metadata()
                .get("ARROW:extension:metadata")
                .map(String::as_str),
            Some(r#"{"encoding": "WKT"}"#)
        );
    }
    assert_eq!(
        schema
            .field(if cfg!(feature = "geo") { 1 } else { 0 })
            .metadata()
            .get("ARROW:extension:name")
            .map(String::as_str),
        Some("google:sqlType:datetime")
    );
    task.abort();
}
