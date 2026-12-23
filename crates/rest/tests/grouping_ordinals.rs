use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn grouping_flags_and_ordinal_sets_preserve_nulls() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let query = "SELECT a, GROUPING(a)-1 AS g FROM (SELECT 1 AS a UNION ALL SELECT NULL) GROUP BY GROUPING SETS(1,()) HAVING GROUPING(a)=0 ORDER BY a";
    let response = super::common::query(app, json!({"query":query,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":"-1"}]},{"f":[{"v":"1"},{"v":"-1"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}
