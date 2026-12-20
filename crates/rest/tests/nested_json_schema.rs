use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn nested_json_preserves_values_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let query = r#"SELECT ARRAY<STRUCT<key INT64, value JSON>>[STRUCT(1 AS key, JSON '{"a":1}' AS value)] AS a"#;
    let response = super::common::query(app, json!({"query":query,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["fields"][1]["type"], "JSON");
    assert_eq!(
        body["rows"][0]["f"][0]["v"][0]["v"]["f"][1]["v"],
        "{\"a\":1}"
    );
}
