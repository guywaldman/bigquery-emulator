use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn strict_float64_from_json_reports_values_and_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (query, ok) in [
        (
            "SELECT FLOAT64(JSON '9.8') AS a, SAFE.FLOAT64(JSON '\"x\"') AS b, FLOAT64(JSON '9007199254740992', wide_number_mode => 'exact') AS c",
            true,
        ),
        (
            "SELECT FLOAT64(JSON '18446744073709551615', wide_number_mode => 'exact')",
            false,
        ),
    ] {
        let (status, body) = super::common::query_sql(&app, &query).await;
        if ok {
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(
                body["rows"][0]["f"],
                json!([{"v":"9.8"},{"v":null},{"v":"9007199254740992.0"}])
            );
            assert!(
                body["schema"]["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|f| f["type"] == "FLOAT")
            );
        } else {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        }
    }
}

#[tokio::test]
async fn double_json_alias_preserves_schema_and_safe_null() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT DOUBLE(JSON '1.1') AS a, SAFE.DOUBLE(JSON '18446744073709551615',wide_number_mode=>'exact') AS b";
    let response = super::common::query(app, json!({"query":query})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"], json!([{"v":"1.1"},{"v":null}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
}
