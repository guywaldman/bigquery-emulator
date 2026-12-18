use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn distinct_having_returns_counts_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT COUNT(DISTINCT v HAVING MAX k) AS hi, COUNT(DISTINCT v HAVING MIN k) AS lo FROM UNNEST([STRUCT(1 AS v, 5 AS k), STRUCT(1 AS v, 5 AS k), STRUCT(2 AS v, 5 AS k), STRUCT(3 AS v, 2 AS k), STRUCT(CAST(NULL AS INT64) AS v, 2 AS k)])";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"], json!([{"v":"2"}, {"v":"1"}]));
}
