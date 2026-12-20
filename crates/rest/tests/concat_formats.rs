use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn concat_preserves_numeric_interval_and_binary_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT CONCAT(NUMERIC '1.20') AS a, CONCAT('a', INTERVAL '1-1' YEAR TO MONTH) AS b, CONCAT(b'a', b'\\x00') AS c";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1.2"},{"v":"a1-1 0 0:0:0"},{"v":"YQA="}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, vec!["STRING", "STRING", "BYTES"]);
}

#[tokio::test]
async fn concat_formats_timestamp_in_request_time_zone() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let q = "SELECT CONCAT('x', TIMESTAMP '2000-01-02 03:04:05.678') AS v";
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type", "application/json").body(Body::from(json!({"query":q,"useLegacySql":false,"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]}).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "x2000-01-02 03:04:05.678-08");
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
}
