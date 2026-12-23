#![cfg(feature = "collation")]

use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn split_with_unicode_collation_returns_string_array() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT SPLIT(COLLATE('defA۝bCdef','und:ci'),'abc') AS s";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"def"},{"v":"def"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
}

#[tokio::test]
async fn instr_with_unicode_collation_returns_position() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT INSTR(COLLATE('αAaA','und:ci'),'aa',1,2) AS n";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][0]["v"], "3");
}
