use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, sql: &str) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let result =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{result}");
    result
}

#[tokio::test]
async fn updates_nested_struct_fields_without_losing_siblings() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE d.t AS SELECT 1 AS id,[STRUCT(10 AS v,[3,4] AS sibling),STRUCT(20 AS v,[5] AS sibling)] AS items", &json!({})).unwrap();
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        e,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let updated = query(
        &app,
        "UPDATE d.t SET (UPDATE items WITH OFFSET AS v SET v=-9 WHERE v=1) WHERE TRUE",
    )
    .await;
    assert_eq!(updated["numDmlAffectedRows"], "1");
    let result = query(&app, "SELECT items FROM d.t").await;
    assert_eq!(result["schema"]["fields"][0]["type"], "RECORD");
    assert_eq!(result["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(
        result["rows"][0]["f"][0]["v"],
        json!([{"v":{"f":[{"v":"10"},{"v":[{"v":"3"},{"v":"4"}]}]}},{"v":{"f":[{"v":"-9"},{"v":[{"v":"5"}]}]}}])
    );
}

#[tokio::test]
async fn failed_nested_row_count_assertion_preserves_all_rows() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.t AS SELECT 1 id,[1,2] a UNION ALL SELECT 2,[3,4]",
        &json!({}),
    )
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        e,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "UPDATE d.t SET (DELETE a WHERE a=2 ASSERT_ROWS_MODIFIED 1) WHERE TRUE";
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let rows = query(&app, "SELECT id,a FROM d.t ORDER BY id").await;
    assert_eq!(
        rows["rows"],
        json!([{"f":[{"v":"1"},{"v":[{"v":"1"},{"v":"2"}]}]},{"f":[{"v":"2"},{"v":[{"v":"3"},{"v":"4"}]}]}])
    );
}
