use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn recursive_cte_forward_reference() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(
        &app,
        "WITH RECURSIVE a AS (SELECT * FROM b), b AS (SELECT 42 AS x) SELECT x FROM a",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"42"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}
