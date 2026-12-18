use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn buckets_and_range_intersections_preserve_values_and_types() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT DATE_BUCKET(DATE '1950-01-04', INTERVAL 2 DAY) AS a, DATE_BUCKET(DATE '1949-12-31', INTERVAL 2 DAY) AS b, FORMAT_DATETIME('%H:%M:%S', DATETIME_BUCKET(DATETIME '2024-01-01 12:37:42', INTERVAL 15 MINUTE)) AS c, UNIX_SECONDS(TIMESTAMP_BUCKET(TIMESTAMP '1969-12-31 23:59:59+00', INTERVAL 30 SECOND, TIMESTAMP '1970-01-01 00:00:00+00')) AS d, RANGE_START(RANGE_INTERSECT(RANGE<DATE> '[2024-01-01, 2024-03-01)', RANGE<DATE> '[2024-02-01, UNBOUNDED)')) AS e";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1950-01-03"},{"v":"1949-12-30"},{"v":"12:30:00"},{"v":"-30"},{"v":"2024-02-01"}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["DATE", "DATE", "STRING", "INTEGER", "DATE"]);
}
