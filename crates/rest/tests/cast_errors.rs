use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn integer_overflow_and_nonfinite_json_report_precise_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, expected) in [
        (
            "SELECT CAST(2147483648 AS INT32)",
            "INT32 cast out of range: 2147483648",
        ),
        ("SELECT CAST(-1 AS UINT32)", "UINT32 cast out of range: -1"),
        ("SELECT CAST(b'\\xff' AS STRING)", "Invalid UTF-8 bytes"),
        (
            "SELECT CAST(b'\\xff' AS STRING FORMAT 'ascii')",
            "Invalid ASCII input",
        ),
        (
            "SELECT CAST(CAST('NaN' AS FLOAT64) AS JSON)",
            "NaN is not a valid JSON number",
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
    }
}
