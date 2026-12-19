use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn conditional_updates_preserve_newer_metadata() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for name in ["empty", "populated"] {
        let fields = if name == "empty" {
            json!([])
        } else {
            json!([{"name":"x","type":"INTEGER"}])
        };
        engine
            .create_table(
                "p",
                "d",
                json!({"tableReference":{"tableId":name},"schema":{"fields":fields}}),
            )
            .unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for path in [
        "/bigquery/v2/projects/p/datasets/d",
        "/bigquery/v2/projects/p/datasets/d/tables/empty",
        "/bigquery/v2/projects/p/datasets/d/tables/populated",
    ] {
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let original: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        let tag = original["etag"].as_str().unwrap();
        let patch = |tag: &str, description: &str| {
            Request::patch(path)
                .header("content-type", "application/json")
                .header("if-match", tag)
                .body(Body::from(json!({"description":description}).to_string()))
                .unwrap()
        };
        let invalid = Request::patch(path)
            .header("content-type", "application/json")
            .header(
                "if-match",
                axum::http::HeaderValue::from_bytes(&[0xff]).unwrap(),
            )
            .body(Body::from(json!({"description":"invalid"}).to_string()))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(invalid).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        let response = app.clone().oneshot(patch(tag, "first")).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let updated: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_ne!(updated["etag"], original["etag"]);
        assert_eq!(
            app.clone()
                .oneshot(patch(tag, "stale"))
                .await
                .unwrap()
                .status(),
            StatusCode::PRECONDITION_FAILED
        );
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let saved: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(saved["description"], "first");
    }
}
