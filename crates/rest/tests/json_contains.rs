use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn json_contains_returns_structural_and_numeric_results() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT JSON_CONTAINS(JSON '[1,[3]]',JSON '3') AS a, JSON_CONTAINS(JSON '1.0',JSON '1') AS b, JSON_CONTAINS(CAST(NULL AS JSON),JSON 'null') AS c";
    let response = super::common::query(app, json!({"query":query})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"false"},{"v":"true"},{"v":null}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "BOOLEAN")
    );
}
