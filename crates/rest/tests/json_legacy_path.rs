use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn extract_functions_accept_legacy_bracket_paths() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let q = r#"SELECT JSON_EXTRACT(JSON '{"a":[1,{"b.c":[10,20]}]}', "$[a][1]['b.c']") AS a, JSON_EXTRACT_SCALAR(JSON '{"a.b":["x","y"]}', "$['a.b'][1]") AS b"#;
    let response = super::common::query(app, json!({"query":q,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"], json!([{"v":"[10,20]"},{"v":"y"}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "JSON");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
}
