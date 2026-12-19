use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn typed_timestamp_array_uses_request_timezone() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let body = json!({"query":"SELECT ARRAY<TIMESTAMP>['2013-02-01 12:34:56.789012', '2014-09-11 01:01:01.001001 UTC'] AS a", "connectionProperties":[{"key":"time_zone", "value":"America/Los_Angeles"}]});
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "TIMESTAMP");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"1359750896.789012"},{"v":"1410397261.001001"}])
    );
}
