use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn decimal_covariance_returns_float_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT COVAR_POP(x,y) p, COVAR_SAMP(x,y) s, CORR(x,y) c FROM UNNEST([STRUCT(BIGNUMERIC '9007199254740992' AS x, BIGNUMERIC '2' AS y), STRUCT(BIGNUMERIC '9007199254740994' AS x, BIGNUMERIC '4' AS y), STRUCT(CAST(NULL AS BIGNUMERIC) AS x, BIGNUMERIC '100' AS y)])";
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
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1.0"},{"v":"2.0"},{"v":"1.0"}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["type"] == "FLOAT")
    );
}
