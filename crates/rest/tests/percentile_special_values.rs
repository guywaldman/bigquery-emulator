use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn respect_nulls_orders_nan_and_infinities() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "WITH p AS (SELECT DISTINCT PERCENTILE_CONT(x, 0 RESPECT NULLS) OVER() AS n, PERCENTILE_CONT(x, 0.25 RESPECT NULLS) OVER() AS nan, PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER() AS mid, PERCENTILE_CONT(x, 1 RESPECT NULLS) OVER() AS hi, PERCENTILE_DISC(x, 0.4 RESPECT NULLS) OVER() AS d FROM UNNEST([CAST(NULL AS FLOAT64), CAST('NaN' AS FLOAT64), CAST('-inf' AS FLOAT64), 1.0, CAST('inf' AS FLOAT64)]) x) SELECT n IS NULL AS n, IS_NAN(nan) AS nan, IS_INF(mid) AND SIGN(mid) = -1 AS mid, IS_INF(hi) AND SIGN(hi) = 1 AS hi, IS_NAN(d) AS d FROM p";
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
            .map(|field| field["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["BOOLEAN"; 5]
    );
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"true"},{"v":"true"},{"v":"true"},{"v":"true"},{"v":"true"}])
    );
}
