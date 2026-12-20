use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn float_array_search_matches_boundary_literals() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let sql =
        "SELECT ARRAY_OFFSETS(ARRAY<FLOAT>[1.1,2.2,3.3,4.4,5.5],e -> e BETWEEN 2.2 AND 4.4) AS v";
    let response = super::common::query(app, json!({"query":sql})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"1"},{"v":"2"},{"v":"3"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
}
