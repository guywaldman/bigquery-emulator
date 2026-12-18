use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn json_array_null_is_not_sql_null() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = r#"SELECT JSON_QUERY_ARRAY(JSON '{"a":[1,null,{"x":2}]}', '$.a') AS native, JSON_QUERY_ARRAY('{"a":[1,null,{"x":2}]}', '$.a') AS text, JSON_QUERY_ARRAY(JSON '{"a":[]}', '$.a') AS empty, JSON_QUERY_ARRAY(JSON '{}', '$.a') IS NULL AS missing, JSON_QUERY_ARRAY('{"a":[1]}', NULL) IS NULL AS null_path, JSON_QUERY_ARRAY('{"a":[1]}', '$.a[1].b') IS NULL AS missing_text"#;
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":query,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "JSON");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":[{"v":"1"},{"v":"null"},{"v":"{\"x\":2}"}]},{"v":[{"v":"1"},{"v":"null"},{"v":"{\"x\":2}"}]},{"v":[]},{"v":"true"},{"v":"true"},{"v":"true"}])
    );
}
