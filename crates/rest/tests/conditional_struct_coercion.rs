use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn conditional_struct_fields_coerce_by_position() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(
        &app,
        "SELECT IF(FALSE,STRUCT(11 AS a),STRUCT(22 AS b)) AS v",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":{"f":[{"v":"22"}]}}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "RECORD");
    assert_eq!(
        body["schema"]["fields"][0]["fields"],
        json!([{"name":"a","type":"INTEGER","mode":"NULLABLE"}])
    );
}
