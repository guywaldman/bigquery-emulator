use axum::http::StatusCode;
use serde_json::json;
#[tokio::test]
async fn order_by_composed_aggregates() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT k, SUM(v) AS total FROM UNNEST([STRUCT('a' AS k, 10 AS v), ('b', 1), ('b', 2)]) GROUP BY k ORDER BY SUM(v)+COUNT(*)";
    let (status, body) = super::common::query_json(app, json!({"query":sql})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["STRING", "INTEGER"]
    );
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"b"},{"v":"3"}]},{"f":[{"v":"a"},{"v":"10"}]}])
    );
}
