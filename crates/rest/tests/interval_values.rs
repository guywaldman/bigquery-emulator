use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn interval_results_preserve_nested_values_and_microseconds() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT [INTERVAL 1 DAY, INTERVAL -2 HOUR] AS a, INTERVAL '0.000008' SECOND / -3 AS d, CAST(INTERVAL 14 MONTH AS STRING) AS s";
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":[{"v":"0-0 1 0:0:0"},{"v":"0-0 0 -2:0:0"}]},{"v":"0-0 0 -0:0:0.000002"},{"v":"1-2 0 0:0:0"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTERVAL");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTERVAL");
    assert_eq!(body["schema"]["fields"][2]["type"], "STRING");
}
