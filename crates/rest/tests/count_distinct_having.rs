use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn distinct_having_returns_counts_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT COUNT(DISTINCT v HAVING MAX k) AS hi, COUNT(DISTINCT v HAVING MIN k) AS lo FROM UNNEST([STRUCT(1 AS v, 5 AS k), STRUCT(1 AS v, 5 AS k), STRUCT(2 AS v, 5 AS k), STRUCT(3 AS v, 2 AS k), STRUCT(CAST(NULL AS INT64) AS v, 2 AS k)])";
    let (status, body) = super::common::query_json(app, json!({"query":sql})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"], json!([{"v":"2"}, {"v":"1"}]));
}
