use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn insert_all_normalizes_timestamp_offsets() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"ts","type":"TIMESTAMP"},{"name":"dt","type":"DATETIME"},{"name":"items","type":"TIMESTAMP","mode":"REPEATED"},{"name":"record","type":"RECORD","fields":[{"name":"ts","type":"TIMESTAMP"}]}]}})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let response = app.clone().oneshot(Request::post("/bigquery/v2/projects/p/datasets/d/tables/t/insertAll").header("content-type", "application/json").body(Body::from(json!({"rows":[{"json":{"ts":"1970-01-01T00:30:00+02:00","dt":"1970-01-01T00:30:00","items":["1969-12-31T23:30:00-02:00",0.25],"record":{"ts":"1970-01-01T00:30:00+02:00"}}},{"json":{"ts":"1969-12-31T23:30:00-02:00","dt":"1969-12-31T23:30:00"}}]}).to_string())).unwrap()).await.unwrap();
    assert!(response.status().is_success());
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(body.get("insertErrors").is_none(), "{body}");
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type", "application/json").body(Body::from(json!({"query":"SELECT UNIX_MICROS(ts), CAST(dt AS STRING), UNIX_MICROS(items[SAFE_OFFSET(0)]), UNIX_MICROS(record.ts) FROM p.d.t ORDER BY ts", "useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    assert!(response.status().is_success());
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"-5400000000"},{"v":"1970-01-01 00:30:00"},{"v":"5400000000"},{"v":"-5400000000"}]},{"f":[{"v":"5400000000"},{"v":"1969-12-31 23:30:00"},{"v":null},{"v":null}]}])
    );
}
