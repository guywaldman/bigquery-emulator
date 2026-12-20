use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn filtered_aggregate_results() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(
        &app,
        "SELECT COUNT(* WHERE x > 0) AS n, SUM(1 / x WHERE x != 0) AS s FROM UNNEST([0,1,2]) x",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"2"},{"v":"1.5"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
}
