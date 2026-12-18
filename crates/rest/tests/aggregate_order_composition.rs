use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn order_by_composed_aggregates() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT k, SUM(v) AS total FROM UNNEST([STRUCT('a' AS k, 10 AS v), ('b', 1), ('b', 2)]) GROUP BY k ORDER BY SUM(v)+COUNT(*)";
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
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["STRING", "INTEGER"]
    );
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"b"},{"v":"3"}]},{"f":[{"v":"a"},{"v":"10"}]}])
    );
}
