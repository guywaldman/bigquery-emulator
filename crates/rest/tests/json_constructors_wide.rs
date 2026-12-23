use axum::http::StatusCode;
use serde_json::{Value, json};
async fn query(app: &axum::Router, sql: &str) -> (StatusCode, Value) {
    super::common::query_json(app.clone(), json!({"query":sql})).await
}
#[tokio::test]
async fn constructors_preserve_first_key_and_wide_numbers() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status,body)=query(&app,"SELECT JSON_ARRAY(BIGNUMERIC '1') AS a, JSON_OBJECT('x',BIGNUMERIC '2','x',3) AS b, SAFE.JSON_OBJECT('x',BIGNUMERIC '1.111111111111111111') AS c").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"[1]"},{"v":"{\"x\":2}"},{"v":null}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "JSON")
    );
    assert_eq!(
        query(&app, "SELECT JSON_ARRAY(BIGNUMERIC '1.111111111111111111')")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}
