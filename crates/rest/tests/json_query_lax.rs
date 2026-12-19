use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, sql: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    (status, body)
}

#[tokio::test]
async fn lax_json_query_handles_recursive_arrays_and_type_boundaries() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = r#"SELECT JSON_QUERY(JSON '{"a":[{"b":1},[{"b":2}],[[{"b":3}]]]}','lax $.a.b') AS a, JSON_QUERY(JSON '{"a":[{"b":1},[{"b":2}],[[{"b":3}]]]}','lax recursive $.a.b') AS b, JSON_QUERY(JSON '1','lax $[1]') AS empty, JSON_QUERY('{"x":null}', 'lax $.x') AS s, JSON_QUERY('invalid', 'lax $.x') AS invalid"#;
    let (status, body) = query(&app, sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"[1]"},{"v":"[1,2,3]"},{"v":"[]"},{"v":"[null]"},{"v":null}])
    );
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["JSON", "JSON", "JSON", "STRING", "STRING"]
    );
    for sql in [
        "SELECT JSON_QUERY(JSON '1','recursive $')",
        "SELECT JSON_QUERY(JSON '1','lax lax $')",
        "SELECT JSON_QUERY(JSON '1','lax $.')",
        "SELECT JSON_QUERY('{\"a\":1}','$[')",
        "SELECT JSON_QUERY(JSON '1',' lax $')",
    ] {
        assert_eq!(query(&app, sql).await.0, StatusCode::BAD_REQUEST);
    }
}
