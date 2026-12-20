use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn aggregates_aliases_and_window_arithmetic() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, rows) in [
        (
            "SELECT CONCAT('total=',CAST(SUM(x) AS STRING)) AS v FROM UNNEST([1,2,3]) x",
            json!([{"f":[{"v":"total=6"}]}]),
        ),
        (
            "SELECT MOD(x,2) k, COUNT(*) c FROM UNNEST([1,2,3]) x GROUP BY k HAVING c=2",
            json!([{"f":[{"v":"1"},{"v":"2"}]}]),
        ),
        (
            "SELECT x, ROW_NUMBER() OVER(ORDER BY x DESC) rn FROM UNNEST([1,2,3]) x QUALIFY rn=2",
            json!([{"f":[{"v":"2"},{"v":"2"}]}]),
        ),
        (
            "SELECT x, x - ROW_NUMBER() OVER(ORDER BY x) AS delta FROM UNNEST([1,2,3]) x ORDER BY x",
            json!([{"f":[{"v":"1"},{"v":"0"}]},{"f":[{"v":"2"},{"v":"0"}]},{"f":[{"v":"3"},{"v":"0"}]}]),
        ),
    ] {
        let (status, body) = super::common::query_sql(&app, &sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}: {body}");
        assert_eq!(body["rows"], rows, "{sql}");
    }
}
