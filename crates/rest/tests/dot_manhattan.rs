use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn vector_dot_and_manhattan_return_float_and_safe_null() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT DOT_PRODUCT(ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3]),ENCODE_VECTOR(ARRAY<FLOAT>[4,5,6])) AS a,MANHATTAN_DISTANCE([1,-2,3],[-4,5,-6]) AS b,SAFE.DOT_PRODUCT([1,2],[3]) AS c";
    let response = super::common::query(app, json!({"query":query})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"32.0"},{"v":"21.0"},{"v":null}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "FLOAT")
    );
}
