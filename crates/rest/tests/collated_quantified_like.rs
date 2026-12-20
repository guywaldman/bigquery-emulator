#![cfg(feature = "collation")]
use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn collated_like_any_uses_unicode_collation() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT COLLATE('defA\u{070f}bCdef','und:ci') LIKE ANY ('%abc%', '%xyz%') AS v";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "true");
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
}
