use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn invalid_time_zones_have_distinct_sanitized_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, expected) in [
        (
            "SELECT EXTRACT(DATE FROM TIMESTAMP '2017-01-01' AT TIME ZONE '')",
            "Invalid empty time zone",
        ),
        (
            "SELECT EXTRACT(DATE FROM TIMESTAMP '2017-01-01' AT TIME ZONE 'secret-invalid-zone')",
            "Invalid time zone",
        ),
        (
            "SELECT EXTRACT(DATE FROM TIMESTAMP '2017-01-01' AT TIME ZONE '+ab:cd')",
            "Invalid time zone",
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
        assert_eq!(body["error"]["message"], expected);
        assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
    }
}
