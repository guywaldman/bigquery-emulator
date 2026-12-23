use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn safe_array_cast_returns_null_for_invalid_element() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let sql = "SELECT SAFE_CAST(['100', 'abc'] AS ARRAY<INT64>) IS NULL AS bad, SAFE_CAST(['1', '2'] AS ARRAY<INT64>)[OFFSET(1)] AS good";
    let response = super::common::query(app, json!({"query":sql})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"], json!([{"v":"true"},{"v":"2"}]));
}
