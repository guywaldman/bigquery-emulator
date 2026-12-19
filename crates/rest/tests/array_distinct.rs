use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn array_distinct_preserves_order_and_rest_null_rules() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (sql, status) in [
        ("SELECT ARRAY_DISTINCT([2,1,3,1]) AS a", StatusCode::OK),
        (
            "SELECT ARRAY_DISTINCT([1,NULL,1]) AS a",
            StatusCode::BAD_REQUEST,
        ),
    ] {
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
        assert_eq!(response.status(), status);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        if status == StatusCode::OK {
            assert_eq!(
                body["rows"][0]["f"][0]["v"],
                json!([{"v":"2"},{"v":"1"},{"v":"3"}])
            );
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
        }
    }
}
