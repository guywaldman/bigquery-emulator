use axum::http::StatusCode;
use serde_json::json;
#[tokio::test]
async fn covariance_comparison_and_arithmetic() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT COVAR_POP(x,x) AS v, COVAR_POP(x,x)>1 AS gt, IF(COVAR_POP(x,x)>1,1,0) AS chosen, COVAR_POP(x,x)+1 AS added FROM UNNEST([1,2,3,4]) x";
    let (status, body) = super::common::query_json(app, json!({"query":sql})).await;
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
    let app = super::common::router(root.path());
    let sql = "SELECT SIGN(CORR(x,x)) AS s, IS_NAN(SIGN(CORR(x,x))) AS n FROM UNNEST([1.0,CAST('inf' AS FLOAT64)]) x";
    let (status, body) = super::common::query_json(app, json!({"query":sql})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    assert_eq!(body["rows"][0]["f"][1]["v"], "true");
}
