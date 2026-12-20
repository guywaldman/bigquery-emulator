use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn covariance_comparison_and_arithmetic() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT COVAR_POP(x,x) AS v, COVAR_POP(x,x)>1 AS gt, IF(COVAR_POP(x,x)>1,1,0) AS chosen, COVAR_POP(x,x)+1 AS added FROM UNNEST([1,2,3,4]) x";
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
        ["FLOAT", "BOOLEAN", "INTEGER", "FLOAT"]
    );
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1.25"},{"v":"true"},{"v":"1"},{"v":"2.25"}])
    );
}

#[tokio::test]
async fn sign_of_correlation_preserves_float_and_nan() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT SIGN(CORR(x,x)) AS s, IS_NAN(SIGN(CORR(x,x))) AS n FROM UNNEST([1.0,CAST('inf' AS FLOAT64)]) x";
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
    assert_eq!(body["rows"][0]["f"][1]["v"], "true");
}
