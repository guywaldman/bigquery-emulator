use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn array_distinct_preserves_order_and_rest_null_rules() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    for (sql, status) in [
        ("SELECT ARRAY_DISTINCT([2,1,3,1]) AS a", StatusCode::OK),
        (
            "SELECT ARRAY_DISTINCT([1,NULL,1]) AS a",
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = super::common::query(app.clone(), json!({"query":sql})).await;
        assert_eq!(response.status(), status);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        if status == StatusCode::OK {
            assert_eq!(
                body["rows"][0]["f"][0]["v"],
                json!([{"v":"2"},{"v":"1"},{"v":"3"}])
            );
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
        }
    }
}
