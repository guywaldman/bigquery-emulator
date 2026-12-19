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
async fn assertion_failure_rolls_back_and_returning_succeeds() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    assert!(
        query(
            &app,
            "CREATE TABLE `p.d.t` AS SELECT 1 AS id UNION ALL SELECT 2"
        )
        .await
        .0
        .is_success()
    );
    let (status, body) = query(
        &app,
        "UPDATE `p.d.t` SET id=3 WHERE TRUE ASSERT_ROWS_MODIFIED 1",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"]["message"],
        "ASSERT_ROWS_MODIFIED expected 1 rows modified, but found 2"
    );
    let (status, body) = query(&app, "SELECT id FROM `p.d.t` ORDER BY id").await;
    assert!(status.is_success());
    assert_eq!(body["rows"], json!([{"f":[{"v":"1"}]},{"f":[{"v":"2"}]}]));
    let (status, body) = query(
        &app,
        "DELETE FROM `p.d.t` WHERE id=1 ASSERT_ROWS_MODIFIED 1 THEN RETURN id",
    )
    .await;
    assert!(status.is_success(), "{body}");
    assert_eq!(body["numDmlAffectedRows"], "1");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"], json!([{"f":[{"v":"1"}]}]));
}
