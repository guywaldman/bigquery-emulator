use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: Router) -> Value {
    let sql = "SELECT CAST(NULL AS ARRAY<INT64>) AS a, ARRAY<INT64>[] AS b, STRUCT(CAST(NULL AS ARRAY<INT64>) AS c) AS s";
    let response = app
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
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn adapter_preserves_null_arrays_and_standard_rest_keeps_bigquery_encoding() {
    let root = tempfile::tempdir().unwrap();
    let adapter = bq_rest::googlesql_router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(adapter).await;
    assert_eq!(body["rows"][0]["f"][0]["v"], Value::Null);
    assert_eq!(body["rows"][0]["f"][1]["v"], json!([]));
    assert_eq!(body["rows"][0]["f"][2]["v"]["f"][0]["v"], Value::Null);
    let rest = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(rest).await;
    assert_eq!(body["rows"][0]["f"][0]["v"], json!([]));
    assert_eq!(body["rows"][0]["f"][1]["v"], json!([]));
    assert_eq!(body["rows"][0]["f"][2]["v"]["f"][0]["v"], json!([]));
}

#[tokio::test]
async fn adapter_preserves_null_arrays_on_each_page() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::googlesql_router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT IF(x=1, CAST(NULL AS ARRAY<INT64>), ARRAY<INT64>[]) AS a FROM UNNEST([1,2]) x ORDER BY x";
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":sql,"useLegacySql":false,"maxResults":1}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let first: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(first["rows"][0]["f"][0]["v"], Value::Null);
    let path = format!(
        "/bigquery/v2/projects/p/queries/{}?pageToken={}&maxResults=1",
        first["jobReference"]["jobId"].as_str().unwrap(),
        first["pageToken"].as_str().unwrap()
    );
    let response = app
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let second: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(second["rows"][0]["f"][0]["v"], json!([]));
}
