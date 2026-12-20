use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn declared_range_ctas_preserves_schema_and_value() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for query in [
        "CREATE TABLE d.t (id INT64, r RANGE<DATE>) AS SELECT 1, RANGE<DATE> '[2024-01-01, UNBOUNDED)'",
        "SELECT id, r FROM d.t",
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
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert!(status.is_success(), "{body}");
        if query.starts_with("SELECT") {
            assert_eq!(body["schema"]["fields"][1]["type"], "RANGE");
            assert_eq!(
                body["schema"]["fields"][1]["rangeElementType"]["type"],
                "DATE"
            );
            assert_eq!(body["rows"][0]["f"][0]["v"], "1");
            assert_eq!(body["rows"][0]["f"][1]["v"], "[2024-01-01, UNBOUNDED)");
        }
    }
}
