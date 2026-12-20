use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn keys_modes_are_case_insensitive() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let q = r#"SELECT JSON_KEYS(JSON '[{"a":{"b":1}}]', 1, mode => 'Lax') AS v"#;
    let response = super::common::query(app, json!({"query":q,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], json!([{"v":"a"}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
}
