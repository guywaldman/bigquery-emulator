use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn extract_bigquery_sketch_and_null() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT HLL_COUNT.EXTRACT(FROM_BASE64('CHAQAhgCIAiCBw0QAhgKIA8yBZ2FAe8z')) AS n, HLL_COUNT.EXTRACT(CAST(NULL AS BYTES)) AS empty";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"], json!([{"v":"2"},{"v":"0"}]));
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "INTEGER")
    );
}

#[tokio::test]
async fn hll_streaming_aggregates_return_typed_results() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let request = axum::http::Request::builder().method("POST").uri("/bigquery/v2/projects/p/queries").header("content-type", "application/json").body(axum::body::Body::from(serde_json::json!({"query":"SELECT HLL_COUNT.EXTRACT(HLL_COUNT.INIT(x)) AS n FROM UNNEST([1,2,2]) x", "useLegacySql":false}).to_string())).unwrap();
    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][0]["v"], "2");
}
