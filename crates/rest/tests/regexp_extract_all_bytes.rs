use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn extract_all_bytes_returns_binary_array() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT REGEXP_EXTRACT_ALL(b'\\xffx\\xff', b'\\xff') AS v";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "BYTES");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"/w=="},{"v":"/w=="}])
    );
}
