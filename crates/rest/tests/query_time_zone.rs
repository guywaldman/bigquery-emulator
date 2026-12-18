use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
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
async fn query_timezone_is_scoped_and_validated() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT UNIX_MICROS(TIMESTAMP '1970-01-01 00:00:00') AS v";
    let (status,body)=query(&app,json!({"query":sql,"useLegacySql":false,"connectionProperties":[{"key":"time_zone","value":"Pacific/Chatham"}]})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "-45900000000");
    let (status, body) = query(&app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "0");
    let (status,_)=query(&app,json!({"query":sql,"useLegacySql":false,"connectionProperties":[{"key":"time_zone","value":"invalid/zone"}]})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
