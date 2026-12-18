use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, sql: &str) -> Value {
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
    assert_eq!(status, StatusCode::OK, "{sql}: {body}");
    body
}

#[tokio::test]
async fn numeric_and_nan_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(&app, "SELECT NUMERIC '1'/NUMERIC '3' AS a, NUMERIC '9007199254740993'/NUMERIC '3' AS b, NUMERIC '0.000000001'*NUMERIC '0.5' AS c, NUMERIC '-0.000000001'*NUMERIC '0.5' AS d, SAFE_MULTIPLY(NUMERIC '99999999999999999999999999999.999999999',NUMERIC '2') AS e, TYPEOF(NUMERIC '1'/NUMERIC '3') AS t").await;
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"0.333333333"},{"v":"3002399751580331.000000000"},{"v":"0.000000001"},{"v":"-0.000000001"},{"v":null},{"v":"NUMERIC"}])
    );
    for field in body["schema"]["fields"].as_array().unwrap().iter().take(5) {
        assert_eq!(field["type"], "NUMERIC");
    }
    let body = query(&app, "SELECT n=n AS a, n!=n AS b, n>1 AS c, n<=n AS d, IS_NAN(LEAST(1.0,n)) AS e, n IS NOT DISTINCT FROM n AS f FROM (SELECT CAST('NaN' AS FLOAT64) AS n)").await;
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"false"},{"v":"true"},{"v":"false"},{"v":"false"},{"v":"true"},{"v":"true"}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "BOOLEAN")
    );
}

#[tokio::test]
#[cfg(feature = "collation")]
async fn unicode_collation_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(&app, "SELECT COLLATE('ABC','und:ci')='abc' AS a, COLLATE('É','und:ci')='é' AS b, COLLATE('ABC','und:ci') IN ('abc','d') AS c, COUNT(DISTINCT COLLATE(x,'und:ci')) AS n FROM UNNEST(['A','a']) x").await;
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"true"},{"v":"true"},{"v":"true"},{"v":"1"}])
    );
    assert_eq!(body["schema"]["fields"][3]["type"], "INTEGER");
    let grouped = query(&app, "SELECT COLLATE(x,'und:ci') AS value, COUNT(*) AS n FROM UNNEST(['A','a','É','é']) x GROUP BY COLLATE(x,'und:ci')").await;
    assert_eq!(grouped["rows"].as_array().unwrap().len(), 2);
    assert!(
        grouped["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["f"][1]["v"] == "2")
    );
    assert_eq!(grouped["schema"]["fields"][0]["type"], "STRING");
}
