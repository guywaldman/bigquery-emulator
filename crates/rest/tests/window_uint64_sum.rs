use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn unsigned_window_sum_returns_integer_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT SUM(CAST(x AS UINT64)) OVER (ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s, TYPEOF(SUM(CAST(x AS UINT64)) OVER ()) AS t FROM UNNEST([1,2,3]) x ORDER BY x";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"UINT64"}]},{"f":[{"v":"3"},{"v":"UINT64"}]},{"f":[{"v":"5"},{"v":"UINT64"}]}])
    );
}
