use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, sql: &str) -> (axum::http::StatusCode, Value) {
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
async fn duplicate_update_from_fails_without_partial_writes() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for sql in [
        "CREATE TABLE `p.d.t` AS SELECT 1 AS id, 0 AS v UNION ALL SELECT 2, 0",
        "CREATE TABLE `p.d.s` AS SELECT 1 AS id, 10 AS v UNION ALL SELECT 1, 10 UNION ALL SELECT 2, 20",
    ] {
        let (status, body) = query(&app, sql).await;
        assert!(status.is_success(), "{body}");
    }
    let (status, body) = query(
        &app,
        "UPDATE `p.d.t` t SET v=s.v FROM `p.d.s` s WHERE t.id=s.id",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body["error"]["message"],
        "UPDATE/MERGE must match at most one source row for each target row"
    );
    for sql in [
        "UPDATE `p.d.t` t SET v=s.v FROM (SELECT id, v FROM `p.d.s`) s WHERE t.id=s.id",
        "UPDATE `p.d.t` t SET v=s.v FROM `p.d.s` s WHERE t.id=s.id THEN RETURN *",
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            body["error"]["message"],
            "UPDATE/MERGE must match at most one source row for each target row"
        );
    }
    let (status, body) = query(&app, "SELECT v FROM `p.d.t` ORDER BY id").await;
    assert!(status.is_success(), "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"0"}]},{"f":[{"v":"0"}]}]));
}

#[tokio::test]
async fn update_json_inside_ctas_struct() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "CREATE TABLE `p.d.t` AS SELECT STRUCT(JSON '{\"x\":1}' AS j) AS s",
    )
    .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = query(&app, "UPDATE `p.d.t` SET s.j.x=2 WHERE TRUE").await;
    assert!(status.is_success(), "{body}");
    assert_eq!(body["numDmlAffectedRows"], "1");
    let (status, body) = query(&app, "SELECT s.j AS j FROM `p.d.t`").await;
    assert!(status.is_success(), "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "JSON");
    assert_eq!(body["rows"][0]["f"][0]["v"], "{\"x\":2}");
}

#[tokio::test]
async fn json_update_reports_the_failed_path_and_rolls_back() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "CREATE TABLE `p.d.j` AS SELECT 1 AS id, JSON '{\"a\":{}}' AS j UNION ALL SELECT 2, JSON '{\"a\":1}'").await;
    assert!(status.is_success(), "{body}");
    let (status, body) = query(&app, "UPDATE `p.d.j` SET j.a.b = 8 WHERE TRUE").await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"]["message"],
        "Cannot SET field of non-object JSON value"
    );
    let (status, body) = query(
        &app,
        "SELECT TO_JSON_STRING(j) AS j FROM `p.d.j` ORDER BY id",
    )
    .await;
    assert!(status.is_success(), "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"{\"a\":{}}"}]},{"f":[{"v":"{\"a\":1}"}]}])
    );
}
