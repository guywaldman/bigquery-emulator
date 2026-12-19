use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn split_and_repeat_follow_null_and_error_semantics() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (query, status) in [
        (
            "SELECT SPLIT('x',NULL) a, REPEAT(NULL,10) b",
            StatusCode::OK,
        ),
        ("SELECT REPEAT('x',-1)", StatusCode::BAD_REQUEST),
        ("SELECT REPEAT('é',5242881)", StatusCode::BAD_REQUEST),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"query":query}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                    .unwrap();
            assert_eq!(body["rows"][0]["f"], json!([{"v":[]},{"v":null}]));
            assert!(
                body["schema"]["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|f| f["type"] == "STRING")
            );
        }
    }
}
