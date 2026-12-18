use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
async fn query(app: &axum::Router, sql: &str) -> (StatusCode, Value) {
    let r = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    (
        r.status(),
        serde_json::from_slice(&to_bytes(r.into_body(), 1_000_000).await.unwrap()).unwrap(),
    )
}
#[tokio::test]
async fn nested_insert_select_and_rollback() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE d.t AS SELECT 1 id, [1,2] a UNION ALL SELECT 2, [8]",
            &json!({}),
        )
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "UPDATE d.t t SET (INSERT a SELECT t.id*10) WHERE TRUE",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["numDmlAffectedRows"], "2");
    let (status, _) = query(
        &app,
        "UPDATE d.t SET (INSERT a VALUES ((SELECT CAST('bad' AS INT64)))) WHERE id=1",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = query(&app, "SELECT id,a FROM d.t ORDER BY id").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":[{"v":"1"},{"v":"2"},{"v":"10"}]}]},{"f":[{"v":"2"},{"v":[{"v":"8"},{"v":"20"}]}]}])
    );
}
