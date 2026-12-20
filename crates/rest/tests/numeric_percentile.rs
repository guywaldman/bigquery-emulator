use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn numeric_percentile_is_exact_and_typed() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, NUMERIC '0.5') OVER() AS p FROM UNNEST([NUMERIC '9007199254740992', NUMERIC '9007199254740994']) x";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "NUMERIC");
    assert_eq!(body["rows"][0]["f"][0]["v"], "9007199254740993.000000000");
}

#[tokio::test]
async fn scientific_literal_union_keeps_numeric_precision() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT x FROM (SELECT CAST(NULL AS NUMERIC) AS x UNION ALL SELECT 1e-9 UNION ALL SELECT 9.007199254740993e15) WHERE x IS NOT NULL ORDER BY x";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "NUMERIC");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"0.000000001"}]},{"f":[{"v":"9007199254740993.000000000"}]}])
    );
}

#[tokio::test]
async fn aggregate_percentile_preserves_nulls_and_bignumeric_precision() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT PERCENTILE_CONT(x, BIGNUMERIC '0.5' RESPECT NULLS) AS p FROM UNNEST([CAST(NULL AS BIGNUMERIC), BIGNUMERIC '9007199254740992.00000000000000000000000000000000000001', BIGNUMERIC '9007199254740992.00000000000000000000000000000000000003', BIGNUMERIC '9007199254740994']) x";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        "9007199254740992.00000000000000000000000000000000000002"
    );
}
