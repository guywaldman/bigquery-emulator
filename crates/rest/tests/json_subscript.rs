use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn json_subscripts_use_literal_keys() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = r#"SELECT j[''] AS empty, j['$'] AS dollar, j['a/b'] AS slash, j['missing'] AS missing, JSON '[1]'['0'] AS wrong_type FROM (SELECT JSON '{"":1,"$":2,"a/b":3}' j)"#;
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
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "JSON")
    );
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1"},{"v":"2"},{"v":"3"},{"v":null},{"v":null}])
    );
}
