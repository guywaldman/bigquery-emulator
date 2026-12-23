use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn standard_deviation_of_extreme_values_is_finite() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql =
        "SELECT STDDEV_SAMP(x) AS s, STDDEV_POP(x) AS p FROM UNNEST([1.0, 2.2e304, -2.2e304]) x";
    let (status, body) = super::common::query_json(app, json!({"query":sql})).await;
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
