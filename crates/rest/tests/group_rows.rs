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

#[tokio::test]
async fn group_rows_supports_structs_from_cte() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "WITH t AS (SELECT 1 AS id, 'a' AS k UNION ALL SELECT 2, 'a') SELECT ARRAY(WITH gr() AS GROUP ROWS SELECT AS STRUCT * FROM gr() ORDER BY id) AS members FROM t";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "RECORD");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":{"f":[{"v":"1"},{"v":"a"}]}},{"v":{"f":[{"v":"2"},{"v":"a"}]}}])
    );
}

#[tokio::test]
async fn multiple_group_rows_subqueries_use_the_same_input() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT (WITH gr() AS GROUP ROWS SELECT COUNT(*) FROM gr()) + (WITH gr() AS GROUP ROWS SELECT SUM(id) FROM gr()) AS n FROM (SELECT 1 AS id UNION ALL SELECT 2) t";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][0]["v"], "5");
}

#[tokio::test]
async fn group_rows_resolves_input_qualifier() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "WITH t AS (SELECT 1 AS id, 'a' AS k UNION ALL SELECT 2, 'a') SELECT ARRAY(WITH gr() AS GROUP ROWS SELECT t.id FROM gr() ORDER BY t.id) AS ids FROM t";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["rows"][0]["f"][0]["v"], json!([{"v":"1"},{"v":"2"}]));
}

#[tokio::test]
async fn group_rows_over_scalar_unnest_preserves_null_logic() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT 5 IN (WITH gr() AS GROUP ROWS SELECT val FROM gr()) AS found FROM UNNEST([1,2,CAST(NULL AS INT64)]) AS val";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(body["rows"][0]["f"][0]["v"], json!(null));
}
