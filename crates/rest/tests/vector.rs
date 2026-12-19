use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, sql: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap(),
    )
}

#[tokio::test]
async fn vector_values_and_safe_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT TYPEOF(ENCODE_VECTOR(ARRAY<FLOAT>[1,2])) AS t, DECODE_VECTOR(ENCODE_VECTOR(ARRAY<FLOAT>[1,2])) AS v, SAFE.COSINE_DISTANCE(ENCODE_VECTOR(ARRAY<FLOAT>[1,2]), ENCODE_VECTOR(ARRAY<FLOAT>[0,0])) AS d").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
    assert_eq!(body["schema"]["fields"][1]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"VECTOR"},{"v":[{"v":"1"},{"v":"2"}]},{"v":null}])
    );
    let (status, body) = query(&app, "SELECT ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3], 2)").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"]["message"],
        "Input ARRAY does not have a matching array_length (3) with the dims (2)"
    );
}
