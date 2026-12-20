use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn system_sample_returns_expected_rows_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT COUNT(*) AS n FROM (SELECT * FROM UNNEST(GENERATE_ARRAY(1, 10))) TABLESAMPLE SYSTEM(100 PERCENT)";
    let response = super::common::query(app, json!({"query": query, "useLegacySql": false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "10");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}
