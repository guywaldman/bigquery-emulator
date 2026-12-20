use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn case_and_extrema_keep_bignumeric_type() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT CASE WHEN TRUE THEN 1 WHEN FALSE THEN NUMERIC '2.5' ELSE BIGNUMERIC '10.123456789123456789' END AS c,LEAST(a,b) AS l,TYPEOF(LEAST(a,b)) AS t,CASE WHEN TRUE THEN a ELSE b END AS column_case FROM (SELECT 2 AS a,BIGNUMERIC '10' AS b)";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"2"},{"v":"BIGNUMERIC"},{"v":"2"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(body["schema"]["fields"][1]["type"], "BIGNUMERIC");
    assert_eq!(body["schema"]["fields"][3]["type"], "BIGNUMERIC");
}
