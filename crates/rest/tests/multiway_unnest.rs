use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn multiway_unnest_returns_typed_columns_and_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let sql = "SELECT * FROM UNNEST([1,2] AS a, ['x'] AS b) WITH OFFSET ORDER BY offset";
    let response = super::common::query(app, json!({"query":sql})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"x"},{"v":"0"}]},{"f":[{"v":"2"},{"v":null},{"v":"1"}]}])
    );
}
