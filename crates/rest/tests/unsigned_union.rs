use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn unsigned_union_preserves_full_range() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let query = "SELECT x FROM (SELECT CAST(NULL AS UINT64) AS x UNION ALL SELECT 18446744073709551615) ORDER BY x";
    let response = super::common::query(app, json!({"query":query,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], Value::Null);
    assert_eq!(body["rows"][1]["f"][0]["v"], "18446744073709551615");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}
