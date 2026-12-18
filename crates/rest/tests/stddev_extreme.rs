use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn standard_deviation_of_extreme_values_is_finite() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql =
        "SELECT STDDEV_SAMP(x) AS s, STDDEV_POP(x) AS p FROM UNNEST([1.0, 2.2e304, -2.2e304]) x";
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
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    let s = body["rows"][0]["f"][0]["v"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    let p = body["rows"][0]["f"][1]["v"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!((s / 2.2e304 - 1.0).abs() < 1e-14);
    assert!((p / 1.7962924780409973e304 - 1.0).abs() < 1e-14);
}
