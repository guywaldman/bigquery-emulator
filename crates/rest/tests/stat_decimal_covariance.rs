use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn decimal_covariance_returns_float_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT COVAR_POP(x,y) p, COVAR_SAMP(x,y) s, CORR(x,y) c FROM UNNEST([STRUCT(BIGNUMERIC '9007199254740992' AS x, BIGNUMERIC '2' AS y), STRUCT(BIGNUMERIC '9007199254740994' AS x, BIGNUMERIC '4' AS y), STRUCT(CAST(NULL AS BIGNUMERIC) AS x, BIGNUMERIC '100' AS y)])";
    let (status, body) = super::common::query_sql(&app, &query).await;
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
