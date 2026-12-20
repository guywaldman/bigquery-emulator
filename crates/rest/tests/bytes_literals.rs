use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn bytes_escapes_and_utf8_casts() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = r#"SELECT b'\1234' AS b, CAST(b'\xe2\x82\xac' AS STRING) AS s, SAFE_CAST(b'\xff' AS STRING) AS n, LENGTH(CAST('\xEE' AS BYTES)) AS l, UPPER(b'aB\xff') AS u, b'Ab' = b'ab' AS eq, SPLIT(b'', b'') AS pieces"#;
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"UzQ="},{"v":"€"},{"v":null},{"v":"2"},{"v":"QUL/"},{"v":"false"},{"v":[{"v":""}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "BYTES");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
}
