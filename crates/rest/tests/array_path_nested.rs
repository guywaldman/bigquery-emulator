use axum::http::StatusCode;
use serde_json::json;
#[tokio::test]
async fn nested_array_path_keeps_integer_schema_and_order() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT v FROM UNNEST([STRUCT([STRUCT(STRUCT([STRUCT(5 AS zz)] AS z) AS y)] AS x), STRUCT([STRUCT(CAST(NULL AS STRUCT<z ARRAY<STRUCT<zz INT64>>>))]), STRUCT([STRUCT(STRUCT([STRUCT(6)]))])].x.y.z.zz) v ORDER BY v";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"], json!([{"f":[{"v":"5"}]},{"f":[{"v":"6"}]}]));
}
