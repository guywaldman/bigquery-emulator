use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn flatten_preserves_json_type_values_and_empty_results() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (query, rows) in [
        (
            r#"SELECT JSON_FLATTEN(JSON '[[1,null],{"a":[2]}]') AS v"#,
            Some(json!([{"v":"1"},{"v":"null"},{"v":"{\"a\":[2]}"}])),
        ),
        ("SELECT JSON_FLATTEN(JSON '[1]') AS v WHERE FALSE", None),
    ] {
        let (status, body) = super::common::query_sql(&app, &query).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if let Some(expected) = rows {
            assert_eq!(body["rows"][0]["f"][0]["v"], expected);
        }
        assert_eq!(body["schema"]["fields"][0]["type"], "JSON");
        assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    }
}
