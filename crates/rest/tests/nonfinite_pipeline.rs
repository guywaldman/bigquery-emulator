use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn nonfinite_classification_pipeline() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":include_str!("nonfinite_pipeline.sql")}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        r#"{"records":10000,"nonnull_records":9000,"nan_records":1000,"finite_sum":39000,"raw_sum_nan":true,"raw_min_nan":true,"raw_max_nan":true}"#
    );
    let sql = "SELECT IF(x='a',1,0) AS a, COUNTIF(x='a') AS b, COUNTIF(x=CASE WHEN TRUE THEN 'a' ELSE 'b' END) AS c FROM UNNEST(['a','b']) x GROUP BY x ORDER BY x";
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
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"1"},{"v":"1"}]},{"f":[{"v":"0"},{"v":"0"},{"v":"0"}]}])
    );
}
