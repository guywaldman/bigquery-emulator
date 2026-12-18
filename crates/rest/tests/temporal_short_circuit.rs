use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn unix_seconds_short_circuits_unselected_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (query, status) in [
        (
            "SELECT IF(TRUE,42,UNIX_SECONDS(PARSE_TIMESTAMP('%F','invalid'))) AS v",
            StatusCode::OK,
        ),
        (
            "SELECT IF(FALSE,42,UNIX_SECONDS(PARSE_TIMESTAMP('%F','invalid'))) AS v",
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":query,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        if status == StatusCode::OK {
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["rows"][0]["f"][0]["v"], "42");
        }
    }
}
