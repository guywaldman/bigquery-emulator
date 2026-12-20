use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn to_json_quotes_nested_nonfinite_values() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT TO_JSON([CAST('inf' AS FLOAT64),CAST('NaN' AS FLOAT64),1.5]) AS v, TO_JSON(STRUCT('NaN' AS label, CAST('-inf' AS FLOAT64) AS n)) AS s";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"[\"Infinity\",\"NaN\",1.5]"},{"v":"{\"label\":\"NaN\",\"n\":\"-Infinity\"}"}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "JSON")
    );
}
