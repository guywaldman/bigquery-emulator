use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn max_having_preserves_extreme_nulls_and_type() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT MAX(v HAVING MAX k) AS x FROM (SELECT CAST(NULL AS INT64) v, 2 k UNION ALL SELECT 5, 1)";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(body["rows"][0]["f"][0]["v"].is_null());
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}
