#![cfg(feature = "geo")]
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use std::time::Duration;
use tower::ServiceExt;

async fn query(app: axum::Router, sql: &str) -> (StatusCode, Value) {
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
    let body =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    (status, body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_spatial_comparisons_and_subsequent_query() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sqls = [
        (
            "SELECT IF(ABS(ST_DISTANCE(ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,0))-111195.0802335329)<0.01,1,0) AS v",
            "1",
            "INTEGER",
        ),
        (
            "SELECT ABS(ST_DISTANCE(ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,0))-111195.0802335329)<0.01 AS v",
            "true",
            "BOOLEAN",
        ),
        (
            "SELECT ST_DISTANCE(ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,0)) < 120000 AS v",
            "true",
            "BOOLEAN",
        ),
        (
            "SELECT 120000 > ST_DISTANCE(ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,0)) AS v",
            "true",
            "BOOLEAN",
        ),
        (
            "SELECT ST_DISTANCE /* keep */ (ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,0)) < 120000 AS v",
            "true",
            "BOOLEAN",
        ),
        (
            "WITH d AS (SELECT ST_DISTANCE(ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,0)) AS n) SELECT n < 120000 AS v FROM d",
            "true",
            "BOOLEAN",
        ),
        (
            "WITH p AS (SELECT ST_GEOGPOINT(0,0) AS a, ST_GEOGPOINT(1,0) AS b) SELECT ST_DISTANCE(a,b) < 120000 AS v FROM p",
            "true",
            "BOOLEAN",
        ),
        ("SELECT 41+1 AS v", "42", "INTEGER"),
        (
            "SELECT 'ST_DISTANCE(x)' = 'ST_DISTANCE(x)' AS v",
            "true",
            "BOOLEAN",
        ),
    ];
    let mut tasks = Vec::new();
    for (sql, expected, typ) in sqls {
        let app = app.clone();
        tasks.push(tokio::spawn(async move {
            (query(app, sql).await, expected, typ)
        }));
    }
    for task in tasks {
        let ((status, body), expected, typ) = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"][0]["f"][0]["v"], expected);
        assert_eq!(body["schema"]["fields"][0]["type"], typ);
    }
    let (status, body) =
        tokio::time::timeout(Duration::from_secs(2), query(app, "SELECT 42 AS ok"))
            .await
            .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"][0]["f"][0]["v"], "42");
}
