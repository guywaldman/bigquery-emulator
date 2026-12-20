use axum::http::StatusCode;

#[tokio::test]
async fn concat_aggregate_zero_limit_returns_null() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT ARRAY_CONCAT_AGG(s.a LIMIT 0) IS NULL AS z FROM UNNEST([STRUCT([1,2] AS a), STRUCT([3] AS a)]) s";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(body["rows"][0]["f"][0]["v"], "true");
}
