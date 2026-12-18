use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, sql: &str) -> (StatusCode, Value) {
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
    let body =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    (status, body)
}

#[tokio::test]
async fn query_function_results_are_serialized_as_bigquery_json() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let cases = [
        (
            "SELECT ARRAY_AGG(DISTINCT x ORDER BY x DESC LIMIT 2) FROM UNNEST([1,3,2,3]) x",
            json!([{ "v": "3" }, { "v": "2" }]),
        ),
        (
            "SELECT ARRAY_AGG(x IGNORE NULLS ORDER BY x DESC LIMIT 2) FROM UNNEST([1,NULL,3,2]) x",
            json!([{ "v": "3" }, { "v": "2" }]),
        ),
        (
            "SELECT ARRAY_AGG(x LIMIT 2) IS NULL FROM UNNEST(ARRAY<INT64>[]) x",
            json!("true"),
        ),
        (
            "SELECT ANY_VALUE(x HAVING MAX -x) FROM UNNEST([1,2,3]) x",
            json!("1"),
        ),
        (
            "SELECT ANY_VALUE(x HAVING MIN -x) FROM UNNEST([1,2,3]) x",
            json!("3"),
        ),
        (
            "SELECT CAST(PERCENTILE_CONT(x,0.5) OVER() AS INT64) FROM UNNEST([1,3,5]) x LIMIT 1",
            json!("3"),
        ),
        (
            "SELECT PERCENTILE_CONT(x,0.25) OVER() FROM UNNEST([1,3,5]) x LIMIT 1",
            json!("2.0"),
        ),
        ("SELECT JSON_TYPE(JSON 'null')", json!("null")),
        ("SELECT JSON_TYPE(JSON '{\"a\":1}')", json!("object")),
        (
            "SELECT JSON_QUERY_ARRAY(JSON '[1,2,3]')",
            json!([{ "v": "1" }, { "v": "2" }, { "v": "3" }]),
        ),
        ("SELECT IEEE_DIVIDE(1,0)", json!("Infinity")),
        ("SELECT IEEE_DIVIDE(-1,0)", json!("-Infinity")),
        ("SELECT IEEE_DIVIDE(0,0)", json!("NaN")),
        (
            "SELECT ROUND(NUMERIC '2.5',0,'ROUND_HALF_EVEN')",
            json!("2.000000000"),
        ),
        (
            "SELECT ROUND(NUMERIC '2.5',0,'ROUND_HALF_AWAY_FROM_ZERO')",
            json!("3.000000000"),
        ),
        (
            "SELECT CAST(NUMERIC '123.450000000' AS STRING)",
            json!("123.45"),
        ),
        (
            "SELECT EXTRACT(ISOWEEK FROM DATE '2021-01-01')",
            json!("53"),
        ),
        (
            "SELECT EXTRACT(HOUR FROM TIMESTAMP '2024-03-10 10:00:00+00' AT TIME ZONE 'America/Los_Angeles')",
            json!("3"),
        ),
    ];
    let mut failures = Vec::new();
    for (sql, expected) in cases {
        let (status, body) = query(&app, sql).await;
        let actual = &body["rows"][0]["f"][0]["v"];
        if status != StatusCode::OK || *actual != expected {
            failures.push(format!(
                "{sql}: status={status}, expected={expected}, body={body}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn synchronous_query_missing_table_is_invalid_query() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT * FROM `p.missing.no_table`").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
}

#[tokio::test]
async fn persisted_global_sort_weights_each_occurrence_by_its_one_based_rank() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (_, schema) = query(&app, "CREATE SCHEMA IF NOT EXISTS bench").await;
    assert_eq!(schema["statementType"], "CREATE_SCHEMA");
    let (status, table) = query(&app, "CREATE TABLE bench.events AS SELECT x AS id, MOD(x,1000) AS amount FROM UNNEST(GENERATE_ARRAY(1,100000)) x").await;
    assert_eq!(status, StatusCode::OK, "{table}");
    let (_, result) = query(&app, "SELECT SUM(rn*amount) FROM (SELECT amount, ROW_NUMBER() OVER(ORDER BY amount,id) rn FROM bench.events)").await;
    let expected: i64 = (1..=100_000).map(|rank| rank * ((rank - 1) / 100)).sum();
    assert_eq!(result["rows"][0]["f"][0]["v"], expected.to_string());
}
