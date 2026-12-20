use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn scalar_value_table_alias_is_scalar() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) =
        super::common::query_sql(&app, "SELECT SUM(v) AS result FROM (SELECT AS VALUE 42) v").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"42"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}
