use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn group_rows_uses_group_input() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.t AS SELECT 1 id, 'A' team UNION ALL SELECT 2, 'A' UNION ALL SELECT 3, 'B'",
        &json!({}),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(e, bq_export::Destinations::new(dir.path().to_owned(), None));
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type", "application/json").body(Body::from(json!({"query":"SELECT team, (WITH gr() AS GROUP ROWS SELECT SUM(id) FROM gr()) AS total FROM d.t GROUP BY team ORDER BY team", "useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"A"},{"v":"3"}]},{"f":[{"v":"B"},{"v":"3"}]}])
    );
}
