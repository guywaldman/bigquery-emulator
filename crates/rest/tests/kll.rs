use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn extract_bigquery_golden_sketches() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT KLL_QUANTILES.EXTRACT_INT64(FROM_BASE64('CHEQCiAEigcYCBoQChoBASIBCioMEgoBAQEBAQEBAQEB'), 4) AS a, KLL_QUANTILES.EXTRACT_POINT_FLOAT64(FROM_BASE64('CHEQAiAKigcsCBoQChoIAAAAAADwWMAiCAAAAAAA0FjAKhIKEAAAAAAA8FjAAAAAAADQWMA='), 1.0) AS b";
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
        json!([{"v":[{"v":"1"},{"v":"3"},{"v":"5"},{"v":"8"},{"v":"10"}]},{"v":"-99.25"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
}

#[tokio::test]
async fn local_kll_roundtrip() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT KLL_QUANTILES.EXTRACT_INT64(KLL_QUANTILES.INIT_INT64(x, weight => 3), 2) AS q FROM UNNEST([1,2,3]) x";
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
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"1"},{"v":"2"},{"v":"3"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
}

#[tokio::test]
async fn external_merge_and_relative_rank_results() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "WITH s AS (SELECT FROM_BASE64('CHEQCiAEigcYCBoQChoBASIBCioMEgoBAQEBAQEBAQEB') AS sketch UNION ALL SELECT KLL_QUANTILES.INIT_INT64(11)) SELECT KLL_QUANTILES.MERGE_INT64(sketch, 2) AS q, KLL_QUANTILES.MERGE_RELATIVE_RANK_INT64(sketch, value => 5, rank_type => 'MIDPOINT') AS r FROM s";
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
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"1"},{"v":"6"},{"v":"11"}])
    );
    let rank = body["rows"][0]["f"][1]["v"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!((rank - 4.5 / 11.0).abs() < 1e-12);
}
