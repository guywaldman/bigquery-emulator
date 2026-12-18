use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn array_errors_are_specific_and_safe_calls_remain_null() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, status, message) in [
        (
            "SELECT ARRAY_ZIP([1], [1,2])",
            StatusCode::BAD_REQUEST,
            Some("ARRAY_ZIP arrays must have equal lengths in STRICT mode"),
        ),
        (
            "SELECT [1][OFFSET(-1)]",
            StatusCode::BAD_REQUEST,
            Some("Array index -1 is out of bounds"),
        ),
        (
            "SELECT [1][ORDINAL(2)]",
            StatusCode::BAD_REQUEST,
            Some("Array index 2 is out of bounds"),
        ),
        ("SELECT [1][SAFE_OFFSET(2)] AS v", StatusCode::OK, None),
        (
            "SELECT SAFE.ARRAY_ZIP([1], [1,2]) AS v",
            StatusCode::OK,
            None,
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
        assert_eq!(response.status(), status, "{sql}");
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        if let Some(message) = message {
            assert_eq!(body["error"]["message"], message, "{sql}");
            assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
        } else if sql.contains("ARRAY_ZIP") {
            assert_eq!(body["rows"][0]["f"][0]["v"], json!([]), "{sql}");
        } else {
            assert!(body["rows"][0]["f"][0]["v"].is_null(), "{sql}");
        }
    }
}
