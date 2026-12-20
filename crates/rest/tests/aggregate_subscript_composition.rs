use axum::http::StatusCode;
use serde_json::json;
#[tokio::test]
async fn indexed_aggregate_composes_with_arithmetic() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT ARRAY_AGG(x ORDER BY x)[OFFSET(0)] + 1 AS a, ARRAY_AGG(STRUCT(x AS v) ORDER BY x)[OFFSET(0)].v * 3 AS b, ARRAY_AGG(x)[SAFE_OFFSET(10)] + 1 AS c FROM UNNEST([2,1]) x";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "INTEGER")
    );
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"2"},{"v":"3"},{"v":null}])
    );
}
