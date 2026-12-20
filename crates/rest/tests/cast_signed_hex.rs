use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn signed_hex_cast_returns_integer() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let query =
        "SELECT CAST('-0x100' AS INT64) AS a, SAFE_CAST('0x8000000000000000' AS INT64) AS b";
    let response = super::common::query(app, json!({"query":query,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"], json!([{"v":"-256"},{"v":null}]));
}
