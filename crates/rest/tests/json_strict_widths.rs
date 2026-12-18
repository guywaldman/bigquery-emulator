use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn strict_json_errors_expose_only_matching_reason() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, expected) in [
        (
            "SELECT UINT32(JSON '-1')",
            "JSON number is out of UINT32 range",
        ),
        (
            "SELECT INT32(JSON '1.5')",
            "JSON number has a fractional part",
        ),
        (
            "SELECT FLOAT(JSON '1e100')",
            "JSON number is out of FLOAT range",
        ),
        (
            "SELECT INT32_ARRAY(JSON '[null]')",
            "JSON input is not an integer",
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":sql,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["error"]["message"], expected, "{sql}");
        assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
    }
}
