use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn safe_division_returns_typed_null() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(&app, "SELECT SAFE.DIV(1,0) AS z, SAFE.DIV(7,2) AS n, SAFE.DIV(NUMERIC '7',NUMERIC '2') AS num, SAFE.DIV(BIGNUMERIC '7',BIGNUMERIC '2') AS big").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":"3"},{"v":"3.000000000"},{"v":"3"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][2]["type"], "NUMERIC");
    assert_eq!(body["schema"]["fields"][3]["type"], "BIGNUMERIC");
}
