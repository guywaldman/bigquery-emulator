use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn aggregate_arithmetic_preserves_values_and_types() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(
        &app,
        "SELECT COUNTIF(x>1)+1 AS n, COVAR_SAMP(x,x*2)+1 AS c FROM UNNEST([1,2,3]) x",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"3"},{"v":"3.0"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
}
