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

#[tokio::test]
async fn bignumeric_window_percentile_uses_numeric_order() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, BIGNUMERIC '0') OVER() AS lo, PERCENTILE_CONT(x, BIGNUMERIC '0.5') OVER() AS mid, PERCENTILE_CONT(x, BIGNUMERIC '1') OVER() AS hi FROM UNNEST([BIGNUMERIC '-100', BIGNUMERIC '-2', BIGNUMERIC '0', BIGNUMERIC '10', BIGNUMERIC '100']) x";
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
        json!([{"v":"-100"},{"v":"0"},{"v":"100"}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "BIGNUMERIC")
    );
}

#[tokio::test]
async fn discrete_bignumeric_percentile_uses_exact_rank() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT DISTINCT PERCENTILE_DISC(x, BIGNUMERIC '0.5') OVER() AS mid, PERCENTILE_DISC(x, BIGNUMERIC '0.50000000000000000000000000000000000001') OVER() AS next FROM UNNEST([BIGNUMERIC '-10', BIGNUMERIC '-100', BIGNUMERIC '-2', BIGNUMERIC '10']) x";
    let response = app
        .clone()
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
    assert_eq!(body["rows"][0]["f"], json!([{"v":"-10"},{"v":"-2"}]));
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "BIGNUMERIC")
    );
    let sql = "SELECT DISTINCT PERCENTILE_DISC(x, 0.375) OVER() AS p FROM UNNEST([NUMERIC '-99999999999999999999999999999.999999999',NUMERIC '0',NUMERIC '99999999999999999999999999999.999999999']) x";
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
    assert_eq!(body["rows"][0]["f"][0]["v"], "0.000000000");
    assert_eq!(body["schema"]["fields"][0]["type"], "NUMERIC");
}
