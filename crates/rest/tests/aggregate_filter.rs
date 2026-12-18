use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn filtered_aggregate_results() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries")
        .header("content-type", "application/json")
        .body(Body::from(json!({"query": "SELECT COUNT(* WHERE x > 0) AS n, SUM(1 / x WHERE x != 0) AS s FROM UNNEST([0,1,2]) x", "useLegacySql": false}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"2"},{"v":"1.5"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
}
