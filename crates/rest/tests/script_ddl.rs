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
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap(),
    )
}

#[tokio::test]
async fn multi_statement_schema_and_table_ddl() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status,body)=query(&app,"CREATE SCHEMA IF NOT EXISTS bench; CREATE TABLE bench.users AS SELECT 1 AS x; SELECT * FROM bench.users").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "SCRIPT");
    assert_eq!(body["rows"][0]["f"][0]["v"], "1");
    let (status, body) = query(&app, "CREATE SCHEMA d3; SELECT 42").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "SCRIPT");
    assert_eq!(body["rows"][0]["f"][0]["v"], "42");
    let (status, body) = query(
        &app,
        "CREATE TABLE d3.t2 AS SELECT 1 AS x; SELECT * FROM d3.t2",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "SCRIPT");
    assert_eq!(body["rows"][0]["f"][0]["v"], "1");
    let (status, _) = query(&app, "CREATE SCHEMA extra; SELECT * FROM extra.missing").await;
    assert!(!status.is_success());
    let (status, _) = query(&app, "CREATE SCHEMA extra").await;
    assert!(!status.is_success());
    let (status, body) = query(&app, "CREATE TEMP FUNCTION f(x INT64) AS (x + 1);").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "CREATE_FUNCTION");
    let (status, body) = query(
        &app,
        "CREATE TEMP FUNCTION f(x INT64) AS (x + 1); SELECT f(1)",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "SCRIPT");
}
