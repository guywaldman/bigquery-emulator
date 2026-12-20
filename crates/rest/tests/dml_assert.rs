use axum::http::StatusCode;
use serde_json::json;

use super::common::query_sql as query;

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
