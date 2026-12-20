use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn quantified_struct_subquery_uses_ordinal_fields() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let q = "SELECT STRUCT(1, 'a') = ALL (SELECT AS STRUCT 1 AS a, 'a' AS b UNION ALL SELECT AS STRUCT 2, 'b') AS a, STRUCT(NULL) = ANY (SELECT AS STRUCT 1 UNION ALL SELECT AS STRUCT 2) AS b";
    let response = super::common::query(app, json!({"query":q,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"], json!([{"v":"false"},{"v":null}]));
    for field in body["schema"]["fields"].as_array().unwrap() {
        assert_eq!(field["type"], "BOOLEAN");
    }
}
