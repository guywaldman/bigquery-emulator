use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn generate_array_numeric_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT GENERATE_ARRAY(BIGNUMERIC '0.1', BIGNUMERIC '0.3', BIGNUMERIC '0.1') AS b";
    let r = app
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
    let status = r.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(r.into_body(), 1000000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "BIGNUMERIC", "{body}");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"0.1"},{"v":"0.2"},{"v":"0.3"}])
    );
}
