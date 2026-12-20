#![cfg(feature = "collation")]
use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn collated_quantified_comparison_returns_boolean() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT COLLATE('É','und:ci') = ANY UNNEST(['e','é']) AS v";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1000000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(body["rows"][0]["f"][0]["v"], "true");
}

#[tokio::test]
async fn collation_in_quantified_subquery_returns_boolean_and_null() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT 'A' = ANY (SELECT 'a' UNION ALL SELECT COLLATE('b','und:ci')) AS a, COLLATE('A','und:ci') != ALL (SELECT 'b' UNION ALL SELECT NULL) AS b";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1000000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"], json!([{"v":"true"},{"v":null}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(body["schema"]["fields"][1]["type"], "BOOLEAN");
}
