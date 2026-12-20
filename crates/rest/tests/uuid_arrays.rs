use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn typed_uuid_arrays_report_values_and_logical_type() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT TYPEOF(ARRAY<UUID>['00000000-0000-0000-0000-000000000001']) AS typ, ARRAY<UUID>['00000000-0000-0000-0000-000000000001'] AS vals";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
    assert_eq!(body["schema"]["fields"][1]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"ARRAY<UUID>"},{"v":[{"v":"00000000-0000-0000-0000-000000000001"}]}])
    );
}

#[tokio::test]
async fn approx_top_count_reports_signed_count() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT TYPEOF(APPROX_TOP_COUNT(x, 1)) AS typ, APPROX_TOP_COUNT(x, 1) AS result FROM UNNEST(ARRAY<UUID>['00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000001']) x";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        "ARRAY<STRUCT<`value` UUID, count INT64>>"
    );
    assert_eq!(body["schema"]["fields"][1]["fields"][1]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][1]["v"][0]["v"]["f"][1]["v"], "2");
}
