use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn indexed_aggregate_composes_with_arithmetic() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT ARRAY_AGG(x ORDER BY x)[OFFSET(0)] + 1 AS a, ARRAY_AGG(STRUCT(x AS v) ORDER BY x)[OFFSET(0)].v * 3 AS b, ARRAY_AGG(x)[SAFE_OFFSET(10)] + 1 AS c FROM UNNEST([2,1]) x";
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
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "INTEGER")
    );
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"2"},{"v":"3"},{"v":null}])
    );
}
