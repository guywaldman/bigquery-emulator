use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn boolean_json_is_not_a_float() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(&app, "SELECT LAX_FLOAT64(JSON 'true') AS t, LAX_FLOAT64(JSON 'false') AS f, LAX_FLOAT64(JSON '1') AS n").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":null},{"v":"1.0"}]}])
    );
    for field in body["schema"]["fields"].as_array().unwrap() {
        assert_eq!(field["type"], "FLOAT");
    }
}
