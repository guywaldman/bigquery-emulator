use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn strict_json_arrays_preserve_values_schema_and_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (query, ok) in [
        (
            "SELECT INT64_ARRAY(JSON '[1,2]') AS i, BOOL_ARRAY(JSON '[true,false]') AS b, DOUBLE_ARRAY(JSON '[1,1.5]') AS f, SAFE.STRING_ARRAY(JSON '[null]') IS NULL AS n",
            true,
        ),
        ("SELECT INT64_ARRAY(JSON '[1,null]')", false),
        ("SELECT SAFE.INT64(CAST(NULL AS STRING))", false),
    ] {
        let (status, body) = super::common::query_sql(&app, &query).await;
        if ok {
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(
                body["rows"][0]["f"],
                json!([{"v":[{"v":"1"},{"v":"2"}]},{"v":[{"v":"true"},{"v":"false"}]},{"v":[{"v":"1.0"},{"v":"1.5"}]},{"v":"true"}])
            );
            let fields = body["schema"]["fields"].as_array().unwrap();
            assert_eq!(
                fields
                    .iter()
                    .map(|f| f["type"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                ["INTEGER", "BOOLEAN", "FLOAT", "BOOLEAN"]
            );
        } else {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        }
    }
}

#[tokio::test]
async fn strict_json_array_error_causes_are_distinct() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (query, message) in [
        (
            "SELECT UINT64_ARRAY(JSON '[0.0,-0.0,1.1,1e100]')",
            "JSON number has a fractional part",
        ),
        (
            "SELECT UINT32_ARRAY(JSON '[0.0,-0.0,1.1,1e100]')",
            "JSON number has a fractional part",
        ),
        (
            "SELECT INT64_ARRAY(JSON '[1e100,1.1]')",
            "JSON number is out of INT64 range",
        ),
        (
            "SELECT INT64_ARRAY(JSON '[1.1,1e100]')",
            "JSON number has a fractional part",
        ),
        (
            "SELECT INT32_ARRAY(JSON '[1e100,1.1]')",
            "JSON number is out of INT32 range",
        ),
        (
            "SELECT UINT32_ARRAY(JSON '[1e100,1.1]')",
            "JSON number is out of UINT32 range",
        ),
        (
            "SELECT UINT64_ARRAY(JSON '[1e100,1.1]')",
            "JSON number is out of UINT64 range",
        ),
        (
            "SELECT UINT64_ARRAY(JSON '[true,1e100]')",
            "JSON input is not an integer",
        ),
        (
            "SELECT INT64_ARRAY(JSON 'true')",
            "JSON input is not an array",
        ),
        (
            "SELECT INT64_ARRAY(JSON '[true]')",
            "JSON input is not an integer",
        ),
        (
            "SELECT INT64_ARRAY(JSON '[1.1]')",
            "JSON number has a fractional part",
        ),
        (
            "SELECT INT64_ARRAY(JSON '[1e100]')",
            "JSON number is out of INT64 range",
        ),
        (
            "SELECT BOOL_ARRAY(JSON '[1]')",
            "JSON input is not a boolean",
        ),
        (
            "SELECT STRING_ARRAY(JSON '[false]')",
            "JSON input is not a string",
        ),
        (
            "SELECT DOUBLE_ARRAY(JSON '[true]')",
            "JSON input is not a number",
        ),
    ] {
        let (status, body) = super::common::query_sql(&app, &query).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["message"], message);
        assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
    }
}
