use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn filtered_array_agg_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT ARRAY_AGG(x WHERE x > 1 ORDER BY x DESC LIMIT 2) a, ARRAY_AGG(x WHERE FALSE) b FROM UNNEST([1,2,3,4]) x";
    let response = app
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
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], json!([{"v":"4"},{"v":"3"}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["rows"][0]["f"][1]["v"], json!([]), "{body}");
}

#[tokio::test]
async fn multi_level_array_agg_reports_unsupported() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT ARRAY_AGG(x IGNORE NULLS GROUP BY y ORDER BY x LIMIT 2) a FROM UNNEST([STRUCT(200 x, 1 y)])";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":query}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
    assert_eq!(
        body["error"]["message"],
        "unsupported multi-level ARRAY_AGG"
    );
}

#[tokio::test]
async fn multi_level_array_agg_groups_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT ARRAY_AGG(DISTINCT x IGNORE NULLS GROUP BY x ORDER BY x LIMIT 2) a FROM UNNEST([200,200,2000]) x";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":query}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"200"},{"v":"2000"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
}
