use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn script_alters_temporary_table_columns() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "CREATE TEMP TABLE t (a INT64); INSERT INTO t VALUES(42); ALTER TABLE t ADD COLUMN b STRING; ALTER TABLE t RENAME COLUMN a TO c; ALTER TABLE t DROP COLUMN b; SELECT c FROM t;";
    let response = app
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
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"42"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}

#[tokio::test]
async fn temp_table_shadows_default_dataset_but_not_qualified_table() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query("p", "CREATE TABLE p.d.shadow (a INT64)", &json!({}))
        .unwrap();
    engine
        .query("p", "INSERT INTO p.d.shadow VALUES(99)", &json!({}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "CREATE TEMP TABLE shadow(a INT64); INSERT INTO shadow VALUES(3); ALTER TABLE _SESSION.shadow ADD COLUMN b INT64; SELECT s.a,p.a AS persistent,s.b FROM shadow s CROSS JOIN p.d.shadow p;";
    let response = app.clone().oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type","application/json").body(Body::from(json!({"query":sql,"useLegacySql":false,"defaultDataset":{"projectId":"p","datasetId":"d"}}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"3"},{"v":"99"},{"v":null}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    let sql = "CREATE TEMP TABLE shadow(a INT64); INSERT INTO shadow VALUES(3); WITH outer_cte AS (WITH shadow AS (SELECT 8 AS a) SELECT a FROM shadow) SELECT a FROM shadow;";
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type","application/json").body(Body::from(json!({"query":sql,"useLegacySql":false,"defaultDataset":{"projectId":"p","datasetId":"d"}}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"3"}]}]));
}
