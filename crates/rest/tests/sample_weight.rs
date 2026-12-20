use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn weighted_reservoir_reports_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT COUNT(*) n, MIN(w) lo, MAX(w) hi FROM (SELECT x FROM UNNEST([1,2,3,4]) x) TABLESAMPLE RESERVOIR(2 ROWS) WITH WEIGHT w";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["INTEGER", "FLOAT", "FLOAT"]
    );
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"2"},{"v":"2.0"},{"v":"2.0"}])
    );
}
