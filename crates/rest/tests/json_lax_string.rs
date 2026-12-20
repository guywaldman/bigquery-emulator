use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn lax_string_formats_json_numbers() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT LAX_STRING(JSON '10.0') AS a, LAX_STRING(JSON '1e100') AS b, LAX_STRING(JSON '\"1e100\"') AS c";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"10"},{"v":"1e+100"},{"v":"1e100"}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "STRING")
    );
}
