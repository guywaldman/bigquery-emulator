use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn typed_null_range_cast() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT CAST(NULL AS RANGE<DATE>) AS d";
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], Value::Null);
    assert_eq!(body["schema"]["fields"][0]["type"], "RANGE");
    assert_eq!(
        body["schema"]["fields"][0]["rangeElementType"]["type"],
        "DATE"
    );
}

#[tokio::test]
async fn range_order_distinguishes_null_and_unbounded() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT r, id FROM (SELECT 1 id, RANGE<DATE> '[UNBOUNDED, 2020-01-01)' r UNION ALL SELECT 2, RANGE<DATE> '[2020-01-01, UNBOUNDED)' UNION ALL SELECT 3, RANGE<DATE> '[2020-01-01, 2020-02-01)' UNION ALL SELECT 4, CAST(NULL AS RANGE<DATE>)) ORDER BY r ASC NULLS LAST";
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "RANGE");
    assert_eq!(
        body["schema"]["fields"][0]["rangeElementType"]["type"],
        "DATE"
    );
    let ids: Vec<_> = body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["f"][1]["v"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["1", "3", "2", "4"]);
}

#[tokio::test]
async fn datetime_range_ctas_retains_civil_bounds() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.query("p", "CREATE TABLE d.t AS SELECT 1 id, RANGE<DATETIME> '[2020-01-01 12:00:00, 2020-01-02 12:00:00)' r UNION ALL SELECT 2, CAST(NULL AS RANGE<DATETIME>)", &json!({})).unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":"SELECT r FROM d.t ORDER BY id","useLegacySql":false})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["schema"]["fields"][0]["rangeElementType"]["type"],
        "DATETIME"
    );
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        "[2020-01-01T12:00:00, 2020-01-02T12:00:00)"
    );
    assert!(body["rows"][1]["f"][0]["v"].is_null());
}
