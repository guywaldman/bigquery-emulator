use axum::http::StatusCode;
use axum::{body::Body, http::Request};
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn sql_time_travel_rest_values_and_errors() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT 1 AS n", &json!({}))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let at = chrono::Utc::now().timestamp_micros();
    e.query("p", "UPDATE `p.d.t` SET n=2", &json!({})).unwrap();
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        e,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let (status, body) = super::common::query_sql(
        &app,
        &format!("SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({at})"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"1"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    let (status, _) = super::common::query_sql(
        &app,
        "SELECT * FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP '2100-01-01 00:00:00+00'",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = super::common::query_sql(&app, "SELECT n FROM `p.d.t`").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"], json!([{"f":[{"v":"2"}]}]));
}

#[tokio::test]
async fn sql_time_travel_after_rest_inserts() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        e,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let insert = |n| {
        Request::post("/bigquery/v2/projects/p/datasets/d/tables/t/insertAll")
            .header("content-type", "application/json")
            .body(Body::from(json!({"rows":[{"json":{"n":n}}]}).to_string()))
            .unwrap()
    };
    assert_eq!(
        app.clone().oneshot(insert(1)).await.unwrap().status(),
        StatusCode::OK
    );
    std::thread::sleep(std::time::Duration::from_millis(2));
    let at = chrono::Utc::now().timestamp_micros();
    assert_eq!(
        app.clone().oneshot(insert(2)).await.unwrap().status(),
        StatusCode::OK
    );
    let (status, body) = super::common::query_sql(
        &app,
        &format!("SELECT n FROM `p.d.t` FOR SYSTEM_TIME AS OF TIMESTAMP_MICROS({at})"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"1"}]}]));
}
