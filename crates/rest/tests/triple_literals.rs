use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn triple_quoted_literals_return_strings_and_bytes() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT '''a'b\\n''' AS s, b\"\"\"a\\xFF\"\"\" AS b";
    let response = super::common::query(app, json!({"query":query})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"], json!([{"v":"a'b\n"},{"v":"Yf8="}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(body["schema"]["fields"][1]["type"], "BYTES");
}
