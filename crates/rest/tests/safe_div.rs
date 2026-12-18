use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn safe_division_returns_typed_null() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type", "application/json").body(Body::from(json!({"query":"SELECT SAFE.DIV(1,0) AS z, SAFE.DIV(7,2) AS n, SAFE.DIV(NUMERIC '7',NUMERIC '2') AS num, SAFE.DIV(BIGNUMERIC '7',BIGNUMERIC '2') AS big", "useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":"3"},{"v":"3.000000000"},{"v":"3"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][2]["type"], "NUMERIC");
    assert_eq!(body["schema"]["fields"][3]["type"], "BIGNUMERIC");
}
