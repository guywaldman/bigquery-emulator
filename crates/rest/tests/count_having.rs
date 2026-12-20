use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn count_having_preserves_values() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let query = "SELECT COUNT(* HAVING MIN k) AS lo, COUNT(v HAVING MAX k) AS hi FROM (SELECT 1 AS k, 2 AS v UNION ALL SELECT 1, NULL UNION ALL SELECT 2, 3 UNION ALL SELECT 2, 4)";
    let response = super::common::query(app, json!({"query":query,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"], json!([{"v":"2"},{"v":"2"}]));
}
