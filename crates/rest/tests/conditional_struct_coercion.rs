use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn conditional_struct_fields_coerce_by_position() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type", "application/json").body(Body::from(json!({"query":"SELECT IF(FALSE,STRUCT(11 AS a),STRUCT(22 AS b)) AS v", "useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":{"f":[{"v":"22"}]}}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "RECORD");
    assert_eq!(
        body["schema"]["fields"][0]["fields"],
        json!([{"name":"a","type":"INTEGER","mode":"NULLABLE"}])
    );
}
