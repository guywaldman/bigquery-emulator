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
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    (status, body)
}
#[tokio::test]
async fn constructors_preserve_first_key_and_wide_numbers() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let (status,body)=query(&app,"SELECT JSON_ARRAY(BIGNUMERIC '1') AS a, JSON_OBJECT('x',BIGNUMERIC '2','x',3) AS b, SAFE.JSON_OBJECT('x',BIGNUMERIC '1.111111111111111111') AS c").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"[1]"},{"v":"{\"x\":2}"},{"v":null}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "JSON")
    );
    assert_eq!(
        query(&app, "SELECT JSON_ARRAY(BIGNUMERIC '1.111111111111111111')")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}
