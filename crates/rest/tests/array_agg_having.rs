use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn array_agg_having_returns_selected_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT ARRAY_AGG(v HAVING MIN k ORDER BY v DESC LIMIT 2) a FROM UNNEST([STRUCT(1 AS k, 1 AS v), STRUCT(1, 3), STRUCT(1, 2), STRUCT(2, 4)])";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], json!([{"v":"3"},{"v":"2"}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
}
