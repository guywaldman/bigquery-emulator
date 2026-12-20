use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn bignumeric_array_literals_and_struct_casts_preserve_precision() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT ARRAY<BIGNUMERIC>[0,1.00000000000000000000000000000000000001,-1e-38] AS v, (CAST(STRUCT(42 AS a) AS STRUCT<b BIGNUMERIC>)).b AS b";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":[{"v":"0"},{"v":"1.00000000000000000000000000000000000001"},{"v":"-0.00000000000000000000000000000000000001"}]},{"v":"42"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["schema"]["fields"][1]["type"], "BIGNUMERIC");
}
