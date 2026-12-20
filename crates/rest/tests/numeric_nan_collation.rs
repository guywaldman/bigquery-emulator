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

#[tokio::test]
#[cfg(feature = "collation")]
async fn collated_distinct_aggregates_return_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(&app, "SELECT ARRAY_LENGTH(ARRAY_AGG(DISTINCT COLLATE(x,'und:ci'))) AS n, STRING_AGG(DISTINCT COLLATE(x,'und:ci')) AS s FROM UNNEST(['a','a']) x").await;
    assert_eq!(body["rows"][0]["f"], json!([{"v":"1"},{"v":"a"}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
}

#[tokio::test]
#[cfg(feature = "collation")]
async fn collated_window_partition_and_aggregate_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(&app, "SELECT x, COUNT(*) OVER (PARTITION BY COLLATE(x,'und:ci')) AS n, MIN(COLLATE(x,'binary')) OVER () AS m FROM UNNEST(['a','A','b']) x ORDER BY x").await;
    assert_eq!(
        body["rows"],
        json!([
            {"f":[{"v":"A"},{"v":"2"},{"v":"A"}]},
            {"f":[{"v":"a"},{"v":"2"},{"v":"A"}]},
            {"f":[{"v":"b"},{"v":"1"},{"v":"A"}]}
        ])
    );
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][2]["type"], "STRING");
}

#[tokio::test]
async fn embedded_nul_string_literal_returns_value_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(&app, r"SELECT 'é\x00z' AS value, LENGTH('\x00') AS n").await;
    assert_eq!(body["rows"][0]["f"], json!([{"v":"é\u{0}z"},{"v":"1"}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}

#[tokio::test]
async fn temporal_cast_named_format_returns_string() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(
        &app,
        "SELECT CAST(DATE '2026-04-28' AS STRING FORMAT 'DAY|Month') AS value",
    )
    .await;
    assert_eq!(body["rows"][0]["f"][0]["v"], "TUESDAY  |April");
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
}

#[tokio::test]
async fn array_float_order_returns_expected_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(
        &app,
        "SELECT a FROM UNNEST([[4.0],[CAST('NaN' AS FLOAT64)],[2.0]]) a ORDER BY a;",
    )
    .await;
    assert_eq!(
        body["rows"],
        json!([
            {"f":[{"v":[{"v":"NaN"}]}]},
            {"f":[{"v":[{"v":"2.0"}]}]},
            {"f":[{"v":[{"v":"4.0"}]}]}
        ])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
}

#[tokio::test]
#[cfg(feature = "collation")]
async fn collated_like_returns_boolean_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(&app, "SELECT COLLATE('aB','und:ci') LIKE 'A%' AS a, COLLATE('aB','binary') LIKE 'A%' AS b, COLLATE(NULL,'und:ci') LIKE 'a%' AS c").await;
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"true"},{"v":"false"},{"v":null}])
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
async fn collated_in_subquery_returns_boolean_and_null() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(&app, "SELECT 'A' IN (SELECT COLLATE('a','und:ci')) AS a, COLLATE('x','und:ci') IN (SELECT CAST(NULL AS STRING)) AS n").await;
    assert_eq!(body["rows"][0]["f"], json!([{"v":"true"},{"v":null}]));
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "BOOLEAN")
    );
    let body = query(&app, "SELECT 'a' IN UNNEST([COLLATE('A','und:ci'),'b']) AS a, COLLATE('x','und:ci') IN UNNEST(['a',NULL]) AS n").await;
    assert_eq!(body["rows"][0]["f"], json!([{"v":"true"},{"v":null}]));
    let body = query(
        &app,
        "SELECT 'A' IN (COLLATE('a','und:ci'),'b') AS a, 'z' IN (COLLATE('a','und:ci'),NULL) AS n",
    )
    .await;
    assert_eq!(body["rows"][0]["f"], json!([{"v":"true"},{"v":null}]));
}
