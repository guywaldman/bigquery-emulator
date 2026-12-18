use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn boolean_json_is_not_a_float() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type", "application/json").body(Body::from(json!({"query":"SELECT LAX_FLOAT64(JSON 'true') AS t, LAX_FLOAT64(JSON 'false') AS f, LAX_FLOAT64(JSON '1') AS n", "useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":null},{"v":"1.0"}]}])
    );
    for field in body["schema"]["fields"].as_array().unwrap() {
        assert_eq!(field["type"], "FLOAT");
    }
}
