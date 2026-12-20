use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn bytes_window_string_agg_schema_and_values() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT STRING_AGG(x, FROM_HEX('00ff')) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS v FROM UNNEST([STRUCT(1 AS i, b'\\xff' AS x), (2, b'\\x00')]) ORDER BY i";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "BYTES");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"/w=="}]},{"f":[{"v":"/wD/AA=="}]}])
    );
}
