use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn grouping_with_trailing_line_comment() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT a, CASE WHEN a IS NULL THEN r'missing--x' ELSE r'ok' END AS label FROM (SELECT 1 AS a) t GROUP BY ROLLUP(a) ORDER BY a -- trailing comment").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":"missing--x"}]},{"f":[{"v":"1"},{"v":"ok"}]}])
    );
}

#[tokio::test]
async fn timestamp_array_zero_step_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT GENERATE_TIMESTAMP_ARRAY(TIMESTAMP '2024-01-01 00:00:00+00', TIMESTAMP '2024-01-01 02:00:00+00', INTERVAL 0 HOUR)").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["message"], "Sequence step cannot be 0");
    let (status, body) = query(&app, "SELECT GENERATE_TIMESTAMP_ARRAY(TIMESTAMP '2024-01-01 00:00:00+00', TIMESTAMP '2024-01-01 02:00:00+00', INTERVAL 1 HOUR) AS v").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "TIMESTAMP");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"1704067200.000000"},{"v":"1704070800.000000"},{"v":"1704074400.000000"}])
    );
}

#[tokio::test]
async fn approximate_top_count_validates_result_count() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for sql in [
        "SELECT APPROX_TOP_COUNT(x, 0) FROM UNNEST([1]) x",
        "SELECT APPROX_TOP_COUNT(x, CAST(NULL AS INT64)) FROM UNNEST([1]) x",
        "SELECT APPROX_TOP_COUNT(x, 100001) FROM UNNEST([1]) x",
        "SELECT APPROX_TOP_SUM(x, x, 100001) FROM UNNEST([1]) x",
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sql}: {body}");
    }
    let (status, body) = query(
        &app,
        "SELECT APPROX_TOP_COUNT(x, 1)[OFFSET(0)].count AS c FROM UNNEST([1,1,2]) x",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][0]["v"], "2");
}

#[tokio::test]
async fn invalid_window_function_arguments_return_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for sql in [
        "SELECT LAG(x, -1) OVER (ORDER BY x) FROM UNNEST([1,2]) x",
        "SELECT LEAD(x, CAST(NULL AS INT64)) OVER (ORDER BY x) FROM UNNEST([1,2]) x",
        "SELECT NTH_VALUE(x, 0) OVER (ORDER BY x) FROM UNNEST([1,2]) x",
        "SELECT NTILE(CAST(NULL AS INT64)) OVER (ORDER BY x) FROM UNNEST([1,2]) x",
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sql}: {body}");
    }
    let (status, body) = query(
        &app,
        "SELECT LAG(x, 1, 9) OVER (ORDER BY x) AS lagged FROM UNNEST([1,2]) x ORDER BY x",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"], json!([{"f":[{"v":"9"}]},{"f":[{"v":"1"}]}]));
}

#[tokio::test]
async fn date_array_zero_step_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT GENERATE_DATE_ARRAY('2016-01-01', '2017-01-01', INTERVAL 0 DAY)",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = query(
        &app,
        "SELECT GENERATE_DATE_ARRAY('2016-01-01', '2016-01-02') AS dates",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "DATE");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"2016-01-01"}, {"v":"2016-01-02"}])
    );
}

#[tokio::test]
async fn untyped_null_result_has_integer_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT NULL AS a FULL UNION DISTINCT CORRESPONDING SELECT NULL AS b",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"], json!([{"v":null},{"v":null}]));
}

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
async fn struct_grouping_union_star_and_window_regressions() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let cases = [
        (
            "SELECT CAST(STRUCT(42 AS a) AS STRUCT<b FLOAT64>) AS v",
            vec![json!({"f":[{"v":{"f":[{"v":"42.0"}]}}]})],
            vec!["RECORD"],
        ),
        (
            "SELECT GROUPING(a)*2+GROUPING(b) AS v FROM (SELECT 1 AS a,2 AS b) GROUP BY CUBE(a,b) ORDER BY v",
            (0..4).map(|n| json!({"f":[{"v":n.to_string()}]})).collect(),
            vec!["INTEGER"],
        ),
        (
            "SELECT 1 AS k,2 AS a FULL OUTER UNION ALL BY NAME SELECT 3 AS k,4 AS b",
            vec![
                json!({"f":[{"v":"1"},{"v":"2"},{"v":null}]}),
                json!({"f":[{"v":"3"},{"v":null},{"v":"4"}]}),
            ],
            vec!["INTEGER", "INTEGER", "INTEGER"],
        ),
        (
            "SELECT * EXCEPT(b) REPLACE(a*10 AS a) FROM (SELECT 1 AS a,2 AS b,3 AS c)",
            vec![json!({"f":[{"v":"10"},{"v":"3"}]})],
            vec!["INTEGER", "INTEGER"],
        ),
        (
            "SELECT x,SUM(x) OVER (PARTITION BY MOD(x,2) ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS v FROM UNNEST([1,2,3,4]) x ORDER BY x",
            vec![
                json!({"f":[{"v":"1"},{"v":"1"}]}),
                json!({"f":[{"v":"2"},{"v":"2"}]}),
                json!({"f":[{"v":"3"},{"v":"4"}]}),
                json!({"f":[{"v":"4"},{"v":"6"}]}),
            ],
            vec!["INTEGER", "INTEGER"],
        ),
    ];
    for (sql, expected, types) in cases {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}: {body}");
        assert_eq!(body["rows"], json!(expected), "{sql}");
        assert_eq!(
            body["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|field| field["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            types,
            "{sql}"
        );
    }
}

#[tokio::test]
async fn positional_struct_array_values_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT [STRUCT(11 AS a,111 AS b),STRUCT(22,222)] AS v",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":[{"v":{"f":[{"v":"11"},{"v":"111"}]}},{"v":{"f":[{"v":"22"},{"v":"222"}]}}]}]}])
    );
    assert_eq!(
        body["schema"]["fields"][0]["fields"],
        json!([{"name":"a","type":"INTEGER","mode":"NULLABLE"},{"name":"b","type":"INTEGER","mode":"NULLABLE"}])
    );
    let (status, body) = query(
        &app,
        "SELECT CAST([STRUCT(11 AS a),STRUCT(22 AS a)] AS ARRAY<STRUCT<b FLOAT64>>) AS v",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":[{"v":{"f":[{"v":"11.0"}]}},{"v":{"f":[{"v":"22.0"}]}}]}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "b");
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["type"], "FLOAT");
}

#[tokio::test]
async fn value_table_and_correlated_struct_parameter() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT ARRAY(SELECT AS STRUCT x AS a FROM UNNEST([1,2]) x ORDER BY x) AS v",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":[{"v":{"f":[{"v":"1"}]}},{"v":{"f":[{"v":"2"}]}}]}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "a");
    let input = json!({"query":"WITH t AS (SELECT @params AS params, 'count' AS k, 99 AS v) SELECT (SELECT v FROM UNNEST(params) WHERE k='price') AS u, (SELECT p.v FROM UNNEST(params) p WHERE p.k='price') AS q FROM t", "useLegacySql":false,"parameterMode":"NAMED","queryParameters":[{"name":"params","parameterType":{"type":"ARRAY","arrayType":{"type":"STRUCT","structTypes":[{"name":"k","type":{"type":"STRING"}},{"name":"v","type":{"type":"INT64"}}]}},"parameterValue":{"arrayValues":[{"structValues":{"k":{"value":"price"},"v":{"value":"42"}}},{"structValues":{"k":{"value":"count"},"v":{"value":"7"}}}]}}]});
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(input.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"42"},{"v":"42"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}

#[tokio::test]
async fn query_function_results_are_serialized_as_bigquery_json() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let cases = [
        ("SELECT SUM(x)+1 FROM UNNEST([1,2]) x", json!("4")),
        ("SELECT SUM(x)+1e0 FROM UNNEST([1.0,2.0]) x", json!("4.0")),
        ("SELECT SUM(x)*2.0 FROM UNNEST([1,2]) x", json!("6.0")),
        ("SELECT AVG(x)*2 FROM UNNEST([1,2]) x", json!("3.0")),
        (
            "SELECT SUM(x)*100/COUNT(*) FROM UNNEST([1,2]) x",
            json!("150.0"),
        ),
        ("SELECT SUM(x)+1*2 FROM UNNEST([1,2]) x", json!("5")),
        (
            "WITH t AS (SELECT 1 AS x UNION ALL SELECT 2) SELECT\nSUM(x)+1 AS `total value` FROM t",
            json!("4"),
        ),
        (
            "SELECT SUM(x)+1 FROM UNNEST([BIGNUMERIC '1.5', BIGNUMERIC '2.5']) x",
            json!("5"),
        ),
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
async fn synchronous_query_missing_resources_return_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "CREATE SCHEMA present").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for sql in [
        "SELECT * FROM `p.missing.no_table`",
        "SELECT * FROM `p.present.no_table`",
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["code"], 404);
        assert!(body["error"]["message"].is_string());
        assert_eq!(body["error"]["errors"][0]["reason"], "notFound");
    }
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

#[tokio::test]
async fn error_function_preserves_user_message_and_short_circuits() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (sql, expected) in [
        ("SELECT ERROR('Oops')", "Oops"),
        ("SELECT ERROR(CONCAT('bad', CHR(10), 'value'))", "bad value"),
        (
            "SELECT ERROR(NULL)",
            "Input to ERROR function must not be NULL",
        ),
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sql}: {body}");
        assert_eq!(body["error"]["message"], expected, "{sql}: {body}");
    }
    let (status, body) = query(&app, "SELECT IF(TRUE, 1, ERROR('unreachable')) AS x").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "1");
}

#[tokio::test]
async fn local_limits_apply_after_null_filtering_distinctness_and_ordering() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (sql, expected) in [
        (
            "SELECT STRING_AGG(x,',' ORDER BY x LIMIT 2) FROM UNNEST(['c','a','b']) x",
            json!("a,b"),
        ),
        (
            "SELECT STRING_AGG(DISTINCT x,'|' ORDER BY x DESC LIMIT 2) FROM UNNEST(['b',NULL,'c','c','a']) x",
            json!("c|b"),
        ),
        (
            "SELECT STRING_AGG(x LIMIT 2) FROM UNNEST(ARRAY<STRING>[]) x",
            json!(null),
        ),
        (
            "SELECT ARRAY_CONCAT_AGG(x.a ORDER BY x.i DESC LIMIT 1) FROM UNNEST([STRUCT([1,2] AS a,1 AS i), STRUCT([3,4] AS a,2 AS i)]) x",
            json!([{"v":"3"},{"v":"4"}]),
        ),
        (
            "SELECT ARRAY_CONCAT_AGG(x.a) FROM UNNEST([STRUCT([1,2] AS a), STRUCT([3,4] AS a)]) x",
            json!([{"v":"1"},{"v":"2"},{"v":"3"},{"v":"4"}]),
        ),
        (
            "SELECT ARRAY_CONCAT_AGG(CAST(NULL AS ARRAY<INT64>)) IS NULL",
            json!("true"),
        ),
    ] {
        let (status, result) = query(&app, sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}: {result}");
        assert_eq!(result["rows"][0]["f"][0]["v"], expected, "{sql}");
    }
}

#[tokio::test]
async fn string_agg_preserves_binary_values() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT STRING_AGG(DISTINCT x, b'\\x00' ORDER BY x DESC LIMIT 2) AS v FROM UNNEST([b'a', NULL, b'\\xff', b'a', b'b']) x").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "BYTES");
    assert_eq!(body["rows"][0]["f"][0]["v"], "/wBi");
    for sql in [
        "SELECT STRING_AGG(b'a', CAST(NULL AS BYTES))",
        "SELECT STRING_AGG('a', CAST(NULL AS STRING))",
        "SELECT STRING_AGG('a', NULL)",
        "SELECT STRING_AGG(b'a', NULL)",
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sql}: {body}");
        assert_eq!(
            body["error"]["message"],
            "Illegal NULL separator in STRING_AGG"
        );
    }
}

#[tokio::test]
async fn json_integer_errors_distinguish_type_and_fraction() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (sql, expected) in [
        ("SELECT INT64(JSON '\"4\"')", "JSON input is not an integer"),
        (
            "SELECT INT64(JSON '10.1')",
            "JSON number has a fractional part",
        ),
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["message"], expected);
    }
    let (status, body) = query(&app, "SELECT SAFE.INT64(JSON '10.1') AS v").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["rows"][0]["f"][0]["v"].is_null());
}

#[tokio::test]
async fn final_arrays_reject_null_elements() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT ARRAY_AGG(x RESPECT NULLS) FROM UNNEST([1,NULL]) x",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["message"], "Array cannot have a null element");
    let (status, body) = query(
        &app,
        "SELECT ARRAY_LENGTH(ARRAY_AGG(x RESPECT NULLS)) AS n FROM UNNEST([1,NULL]) x",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "2");
    let (status, body) = query(&app, "DECLARE x ARRAY<INT64> DEFAULT [1,NULL]; SELECT x").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = query(
        &app,
        "DECLARE x ARRAY<INT64> DEFAULT [1,NULL]; SELECT ARRAY_LENGTH(x) AS n",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "2");
    let generic = bq_rest::googlesql_router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&generic, "SELECT [1,NULL] AS a").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], json!([{"v":"1"},{"v":null}]));
}

#[tokio::test]
async fn aggregate_result_types() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (sql, typ, value) in [
        ("SELECT SUM(x) FROM UNNEST([1,2]) x", "INTEGER", "3"),
        (
            "SELECT SUM(x) OVER () FROM UNNEST([1,2]) x LIMIT 1",
            "INTEGER",
            "3",
        ),
        (
            "SELECT COUNTIF(x) FROM UNNEST(ARRAY<BOOL>[]) x",
            "INTEGER",
            "0",
        ),
        ("SELECT AVG(x) FROM UNNEST([1,2]) x", "FLOAT", "1.5"),
        (
            "SELECT AVG(x) OVER () FROM UNNEST([1,2]) x LIMIT 1",
            "FLOAT",
            "1.5",
        ),
        (
            "SELECT AVG(x) FROM UNNEST([NUMERIC '1.000000001', NUMERIC '1.000000003']) x",
            "NUMERIC",
            "1.000000002",
        ),
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}: {body}");
        assert_eq!(body["schema"]["fields"][0]["type"], typ, "{sql}");
        assert_eq!(body["rows"][0]["f"][0]["v"], value, "{sql}");
    }
}

#[tokio::test]
async fn trailing_null_predicates_remain_usable() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for sql in [
        "CREATE SCHEMA d",
        "CREATE TABLE d.probe (id INT64, score FLOAT64, active BOOL)",
        "INSERT INTO d.probe VALUES (1,NULL,NULL),(2,2,NULL)",
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}: {body}");
    }
    for (sql, expected) in [
        (
            "SELECT COUNT(*) FROM UNNEST([1,2,3]) a LEFT JOIN UNNEST([2,3]) b ON a=b WHERE b IS NULL",
            "1",
        ),
        ("SELECT COUNT(*) FROM d.probe WHERE score IS NULL", "1"),
        ("SELECT COUNT(*) FROM d.probe WHERE active IS NULL", "2"),
        ("SELECT COUNT(*) FROM d.probe WHERE active IS NULL   ", "2"),
        (
            "SELECT COUNT(*) FROM d.probe WHERE active IS NULL /* trailing */",
            "2",
        ),
        ("SELECT 1", "1"),
    ] {
        let (status, body) = query(&app, sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}: {body}");
        assert_eq!(body["rows"][0]["f"][0]["v"], expected, "{sql}");
    }
}

#[tokio::test]
async fn json_set_and_percentile_respect_nulls_return_expected_values() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, result) = query(&app, "SELECT JSON_SET(JSON '{}', '$.x', JSON '[]', '$.x[2].y', 42) AS v, TYPEOF(JSON_SET(JSON '[1]', '$[3]', 42)) AS t").await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["schema"]["fields"][0]["type"], "JSON");
    assert_eq!(
        result["rows"][0]["f"][0]["v"],
        "{\"x\":[null,null,{\"y\":42}]}"
    );
    assert_eq!(result["rows"][0]["f"][1]["v"], "JSON");
    let (status, result) = query(&app, "SELECT DISTINCT PERCENTILE_CONT(x,0.5 RESPECT NULLS) OVER() AS c, PERCENTILE_DISC(x,0.5 RESPECT NULLS) OVER() AS d, PERCENTILE_CONT(x,0.5 IGNORE NULLS) OVER() AS ci, PERCENTILE_DISC(x,0.5 IGNORE NULLS) OVER() AS di FROM UNNEST([NULL,2,4,6]) x").await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["rows"][0]["f"],
        json!([{"v":"3.0"},{"v":"2"},{"v":"4.0"},{"v":"4"}])
    );
    assert_eq!(result["schema"]["fields"][0]["type"], "FLOAT");
    assert_eq!(result["schema"]["fields"][1]["type"], "INTEGER");
}

#[tokio::test]
async fn json_conversion_and_mutation_preserve_values_and_nulls() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT TO_JSON_STRING(STRUCT(9007199254740993 AS n, b'hello' AS b)) AS encoded, JSON_TYPE(TO_JSON(CAST(NULL AS INT64))) AS kind, TO_JSON(CAST(NULL AS INT64)) IS NULL AS is_null, LAX_FLOAT64(JSON 'true') AS boolean_value, JSON_REMOVE(JSON '[1,2,3,4]', '$[1]', '$[1]') AS removed, JSON_STRIP_NULLS(JSON '{\"a\":null,\"b\":[1,null]}') AS stripped";
    let (status, result) = query(&app, sql).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["rows"][0]["f"],
        json!([{"v":"{\"n\":\"9007199254740993\",\"b\":\"aGVsbG8=\"}"},{"v":"null"},{"v":"false"},{"v":null},{"v":"[1,4]"},{"v":"{\"b\":[1]}"}])
    );
    assert_eq!(result["schema"]["fields"][4]["type"], "JSON");
    let (status, _) = query(
        &app,
        "SELECT PARSE_JSON('{\"v\":922337203685477580701}', wide_number_mode => 'exact')",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, result) = query(
        &app,
        "SELECT PARSE_JSON('{\"v\":922337203685477580701}', wide_number_mode => 'round') AS v",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["schema"]["fields"][0]["type"], "JSON");
}

#[tokio::test]
async fn json_keys_reports_paths_and_type() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, result) = query(
        &app,
        "SELECT JSON_KEYS(JSON '{\"a\":[[{\"b\":1}]]}', mode => 'lax recursive') AS keys",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(result["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(
        result["rows"][0]["f"][0]["v"],
        json!([{"v":"a"},{"v":"a.b"}])
    );
    let (status, _) = query(&app, "SELECT JSON_KEYS(JSON '{}', 0)").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn contains_substr_handles_nested_nulls_and_json_scope() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, result) = query(&app, "SELECT CONTAINS_SUBSTR(('Ⅸ', NULL), 'ix') AS found, CONTAINS_SUBSTR(('x', NULL), 'ix') AS unknown, CONTAINS_SUBSTR(JSON '{\"a\":\"b\"}', 'a', json_scope => 'JSON_KEYS') AS key").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        result["rows"][0]["f"],
        json!([{"v":"true"},{"v":null},{"v":"true"}])
    );
    assert!(
        result["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["type"] == "BOOLEAN")
    );
    assert_eq!(
        query(&app, "SELECT CONTAINS_SUBSTR('x', NULL)").await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn base32_chr_and_edit_distance_options() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, result) = query(&app, "SELECT TO_BASE32(b'foo') AS enc, FROM_BASE32('MZXW6===') AS dec, CHR(0) AS c, EDIT_DISTANCE('kitten', 'sitting', max_distance => 2) AS d").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        result["rows"][0]["f"],
        json!([{"v":"MZXW6==="},{"v":"Zm9v"},{"v":""},{"v":"2"}])
    );
    assert_eq!(
        result["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["STRING", "BYTES", "STRING", "INTEGER"]
    );
    let (status, result) = query(&app, "SELECT EDIT_DISTANCE('🦀é', '🦀e', 9223372036854775807) AS d, FROM_BASE32('74AA====') AS b, EDIT_DISTANCE('a', 'b', CAST(NULL AS INT64)) AS n").await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["rows"][0]["f"],
        json!([{"v":"1"},{"v":"/wA="},{"v":null}])
    );
    for input in ["MY======MY======", "MZ======"] {
        let (status, result) = query(&app, &format!("SELECT FROM_BASE32('{input}')")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
    }
}

#[tokio::test]
async fn parameterized_numeric_rounds_and_rejects_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    assert_eq!(
        query(&app, "CREATE TABLE `p.d.n` (v NUMERIC(5,2))").await.0,
        StatusCode::OK
    );
    let schema = engine.get_table("p", "d", "n").unwrap()["schema"].clone();
    assert_eq!(schema["fields"][0]["precision"], "5");
    assert_eq!(schema["fields"][0]["scale"], "2");
    assert_eq!(
        query(&app, "INSERT INTO `p.d.n` VALUES (1.125)").await.0,
        StatusCode::OK
    );
    let (status, result) = query(&app, "SELECT v FROM `p.d.n`").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["rows"][0]["f"][0]["v"], "1.13");
    let (status, aggregate) = query(&app, "SELECT SUM(v) AS s, AVG(v) AS a FROM `p.d.n`").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        aggregate["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["type"] == "NUMERIC")
    );
    assert_eq!(
        query(&app, "INSERT INTO `p.d.n` VALUES (1000)").await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn binary_split_and_regex_preserve_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = r"SELECT SPLIT(b'\xff\x00a', b'\x00') AS parts, REGEXP_EXTRACT(b'\xff\x00a', br'(\x00.)') AS match, b'a_b' LIKE br'a\_b' AS matches, 'a%b' LIKE r'a\%b' AS escaped, NULL LIKE 'x' AS null_value";
    let (status, result) = query(&app, sql).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        result["rows"][0]["f"],
        json!([{"v":[{"v":"/w=="},{"v":"YQ=="}]},{"v":"AGE="},{"v":"true"},{"v":"true"},{"v":null}])
    );
    assert_eq!(result["schema"]["fields"][0]["type"], "BYTES");
    assert_eq!(result["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(result["schema"]["fields"][1]["type"], "BYTES");
    assert_eq!(result["schema"]["fields"][2]["type"], "BOOLEAN");
}

#[tokio::test]
async fn update_nested_struct_fields_preserves_atomicity() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for sql in [
        "CREATE TABLE `p.d.t` (id INT64, s STRUCT<a INT64, b INT64>)",
        "INSERT INTO `p.d.t` VALUES (1, STRUCT(1 AS a, 2 AS b)), (2, NULL)",
        "UPDATE `p.d.t` SET s.a = s.b, s.b = s.a WHERE id = 1",
    ] {
        let (status, _) = query(&app, sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}");
    }
    let (status, _) = query(&app, "UPDATE `p.d.t` SET s.a = 9 WHERE TRUE").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = query(&app, "SELECT s.a, s.b FROM `p.d.t` WHERE id = 1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"], json!([{"f":[{"v":"2"},{"v":"1"}]}]));
}

#[tokio::test]
async fn update_json_object_fields_preserves_atomicity() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for sql in [
        "CREATE TABLE `p.d.j` (id INT64, j JSON)",
        "INSERT INTO `p.d.j` VALUES (1, JSON '{}'), (2, JSON '{\"a\":1}')",
        "UPDATE `p.d.j` SET j.a.b = 7 WHERE id = 1",
    ] {
        assert_eq!(query(&app, sql).await.0, StatusCode::OK, "{sql}");
    }
    assert_eq!(
        query(&app, "UPDATE `p.d.j` SET j.a.b = 8 WHERE TRUE")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (status, body) = query(&app, "SELECT j FROM `p.d.j` WHERE id = 1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["type"], "JSON");
    assert_eq!(body["rows"], json!([{"f":[{"v":"{\"a\":{\"b\":7}}"}]}]));
    let (status, body) = query(
        &app,
        "UPDATE `p.d.j` SET j['a']['items'][2] = 42 WHERE id = 1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["numDmlAffectedRows"], "1");
    let (status, body) = query(&app, "SELECT j FROM `p.d.j` WHERE id = 1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["type"], "JSON");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        "{\"a\":{\"b\":7,\"items\":[null,null,42]}}"
    );
    let body = json!({
        "query": "UPDATE `p.d.j` SET j['a']['items'][@index] = @value WHERE id = @id",
        "useLegacySql": false,
        "queryParameters": [
            {"name":"index","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}},
            {"name":"value","parameterType":{"type":"INT64"},"parameterValue":{"value":"9"}},
            {"name":"id","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}},
        ],
    });
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (status, body) = query(&app, "SELECT j FROM `p.d.j` WHERE id = 1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        "{\"a\":{\"b\":7,\"items\":[null,9,42]}}"
    );
}

#[tokio::test]
async fn union_struct_fields_are_matched_by_position() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT STRUCT(11 AS x, 22 AS y) AS s UNION ALL SELECT STRUCT(33 AS y, 44 AS x) AS s",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "x");
    assert_eq!(
        body["rows"],
        json!([
            {"f":[{"v":{"f":[{"v":"11"},{"v":"22"}]}}]},
            {"f":[{"v":{"f":[{"v":"33"},{"v":"44"}]}}]}
        ])
    );
}

#[tokio::test]
async fn dml_returning_exposes_rows_and_affected_count() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    assert_eq!(
        query(&app, "CREATE TABLE `p.d.r` (id INT64, v STRING)")
            .await
            .0,
        StatusCode::OK
    );
    let (status, body) = query(
        &app,
        "INSERT INTO `p.d.r` VALUES (1, 'a'), (2, 'b') THEN RETURN id, v",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["numDmlAffectedRows"], "2");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"a"}]},{"f":[{"v":"2"},{"v":"b"}]}])
    );
    let (status, body) = query(
        &app,
        "UPDATE `p.d.r` SET v = 'c' WHERE id = 1 THEN RETURN id, v",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["numDmlAffectedRows"], "1");
    assert_eq!(body["rows"], json!([{"f":[{"v":"1"},{"v":"c"}]}]));
}

#[tokio::test]
async fn decimal_cast_literals_preserve_exact_input() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT CAST(-123456789.123456789 AS NUMERIC) AS n, CAST(999.9999999999999999999 AS BIGNUMERIC) AS b, 0.1 + 0.2 = 0.3 AS same").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"-123456789.123456789"},{"v":"999.9999999999999999999"},{"v":"false"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "NUMERIC");
    assert_eq!(body["schema"]["fields"][1]["type"], "BIGNUMERIC");
}

#[tokio::test]
async fn bignumeric_order_works_for_computed_and_array_subqueries() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    assert_eq!(query(&app, "CREATE TABLE `p.d.t` AS SELECT BIGNUMERIC '222' AS x UNION ALL SELECT BIGNUMERIC '3' UNION ALL SELECT BIGNUMERIC '-1000' UNION ALL SELECT BIGNUMERIC '-123456789'").await.0, StatusCode::OK);
    let (status, body) = query(&app, "SELECT x FROM `p.d.t` ORDER BY x * 2 DESC").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"222"}]},{"f":[{"v":"3"}]},{"f":[{"v":"-1000"}]},{"f":[{"v":"-123456789"}]}])
    );
    let (status, body) = query(
        &app,
        "SELECT * FROM UNNEST(ARRAY(SELECT x FROM `p.d.t` ORDER BY x ASC)) x WITH OFFSET pos",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"-123456789"},{"v":"0"}]},{"f":[{"v":"-1000"},{"v":"1"}]},{"f":[{"v":"3"},{"v":"2"}]},{"f":[{"v":"222"},{"v":"3"}]}])
    );
}

#[tokio::test]
async fn array_reduce_index_and_ignore_nulls_use_original_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT ARRAY_REDUCE([10,NULL,30], 0, (a,x,i)->a+x*(i+1), ignore_nulls => true) AS v",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"], json!([{"f":[{"v":"100"}]}]));
}

#[tokio::test]
async fn bytes_bit_aggregates_return_bytes_and_validate_lengths() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT BIT_AND(x) AS a, BIT_OR(x) AS o, BIT_XOR(DISTINCT x) AS d FROM UNNEST([b'aa', b'ab', b'aa']) x").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"YWA="},{"v":"YWM="},{"v":"AAM="}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "BYTES");
    let (status, body) = query(&app, "SELECT BIT_AND(x, mode => 'PAD') AS a, BIT_OR(x, mode => 'PAD') AS o, BIT_XOR(x, mode => 'PAD') AS z FROM UNNEST([b'\\x01\\x02', b'\\x01', b'\\x01\\x02\\x03']) x").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"AQAA"},{"v":"AQID"},{"v":"AQAD"}]}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "BYTES")
    );
    assert_eq!(
        query(&app, "SELECT BIT_AND(x) FROM UNNEST([b'a', b'aa']) x")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn large_unsigned_ctas_window_range_uses_unscaled_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "CREATE TABLE d.t AS SELECT 1 id, CAST(NULL AS INT64) a, CAST(NULL AS UINT64) x UNION ALL SELECT 2, 0, 0 UNION ALL SELECT 3, 1, 1 UNION ALL SELECT 4, 3, 3 UNION ALL SELECT 5, 9223372036854775807, 18446744073709551615").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = query(&app, "SELECT id, MIN(id) OVER w lo, MAX(id) OVER w hi FROM d.t WINDOW w AS (ORDER BY x RANGE BETWEEN UNBOUNDED PRECEDING AND 2 PRECEDING) ORDER BY id").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([
            {"f":[{"v":"1"},{"v":"1"},{"v":"1"}]},
            {"f":[{"v":"2"},{"v":"1"},{"v":"1"}]},
            {"f":[{"v":"3"},{"v":"1"},{"v":"1"}]},
            {"f":[{"v":"4"},{"v":"1"},{"v":"3"}]},
            {"f":[{"v":"5"},{"v":"1"},{"v":"4"}]}
        ])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "INTEGER")
    );
}

#[tokio::test]
async fn cot_zero_uses_error_or_safe_null() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    assert_eq!(
        query(&app, "SELECT COT(0)").await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, body) = query(
        &app,
        "SELECT SAFE.COT(0) AS z, COT(1) AS v, IS_NAN(COT(IEEE_DIVIDE(1,0))) AS inf, IS_NAN(SEC(IEEE_DIVIDE(-1,0))) AS sec, IS_NAN(CSC(IEEE_DIVIDE(1,0))) AS csc",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["rows"][0]["f"][0]["v"].is_null());
    assert_eq!(body["rows"][0]["f"][2]["v"], "true");
    assert_eq!(body["rows"][0]["f"][3]["v"], "true");
    assert_eq!(body["rows"][0]["f"][4]["v"], "true");
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
}

#[tokio::test]
async fn numeric_round_returns_numeric_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT ROUND(NUMERIC '2.45', 1) AS p, ROUND(NUMERIC '-2.45', 1) AS n",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"2.500000000"},{"v":"-2.500000000"}]}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "NUMERIC")
    );
    let (status, body) = query(&app, "SELECT ROUND(NUMERIC '9007199254740993.456789123', n) AS v FROM UNNEST([1, 2]) n ORDER BY n").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"9007199254740993.500000000"}]},{"f":[{"v":"9007199254740993.460000000"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "NUMERIC");
}

#[tokio::test]
async fn window_correlation_same_values_is_one() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(
        &app,
        "SELECT CORR(x,y) OVER () AS c FROM (SELECT 1 AS x,1 AS y UNION ALL SELECT 2,2)",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1.0"}]},{"f":[{"v":"1.0"}]}])
    );
}

#[tokio::test]
async fn any_value_having_uses_extremal_keys_before_null_filtering() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT ANY_VALUE(v HAVING MAX k) AS hi, ANY_VALUE(v HAVING MIN k) AS lo FROM UNNEST([STRUCT(1 AS k, 'low' AS v), STRUCT(2 AS k, CAST(NULL AS STRING) AS v)])").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"], json!([{"f":[{"v":null},{"v":"low"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
}

#[tokio::test]
async fn grouping_sets_evaluate_expressions_from_grouped_columns() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT a, a+1 AS next, COUNT(*) AS n FROM (SELECT 10 AS a UNION ALL SELECT 10) t GROUP BY GROUPING SETS(a,a+1) ORDER BY a, next").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":null},{"v":"2"}]},{"f":[{"v":"10"},{"v":"11"},{"v":"2"}]}])
    );
}

#[tokio::test]
async fn numeric_variance_preserves_high_precision_and_nonfinite_semantics() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT VAR_SAMP(x) AS v, STDDEV_POP(x) AS s FROM UNNEST([NUMERIC '100000000000000000.1', NUMERIC '100000000000000000.2']) x").await;
    assert_eq!(status, StatusCode::OK);
    let row = body["rows"][0]["f"].as_array().unwrap();
    assert!((row[0]["v"].as_str().unwrap().parse::<f64>().unwrap() - 0.005).abs() < 1e-14);
    assert!((row[1]["v"].as_str().unwrap().parse::<f64>().unwrap() - 0.05).abs() < 1e-14);
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    let (status, body) = query(
        &app,
        "SELECT IS_NAN(VAR_POP(CAST('inf' AS FLOAT64))) AS n FROM UNNEST([1])",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"][0]["f"][0]["v"], "true");
}

#[tokio::test]
async fn numeric_window_over_union_with_boolean_columns_is_exact() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT MIN(v) OVER () AS lo FROM (SELECT TRUE AS flag, CAST(NULL AS NUMERIC) AS v UNION ALL SELECT FALSE, 3.5 UNION ALL SELECT TRUE, NUMERIC '-99999999999999999999999999999.999999999') LIMIT 1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["type"], "NUMERIC");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        "-99999999999999999999999999999.999999999"
    );
}

#[tokio::test]
async fn elementwise_decimal_averages_preserve_type_and_precision() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "WITH t AS (SELECT [BIGNUMERIC '1.00000000000000000000000000000000000001'] a UNION ALL SELECT [BIGNUMERIC '2']) SELECT ELEMENTWISE_AVG(a) AS v FROM t").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"][0]["v"][0]["v"],
        "1.50000000000000000000000000000000000001"
    );
}

#[tokio::test]
async fn temporary_sql_aggregate_function_executes_in_script() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status,body)=query(&app,"CREATE TEMP AGGREGATE FUNCTION squares(x INT64) AS (SUM(x*x)); SELECT squares(x) AS n FROM UNNEST([1,2,3]) x").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][0]["v"], "14");
}

#[tokio::test]
async fn nested_delete_preserves_array_order_and_counts_rows() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, _) = query(
        &app,
        "CREATE TABLE `p.d.t` AS SELECT 1 AS id, [3,1,2,1] AS a",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = query(&app, "UPDATE `p.d.t` SET (DELETE a WHERE a=1) WHERE id=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["numDmlAffectedRows"], "1");
    let (status, body) = query(&app, "SELECT a FROM `p.d.t`").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["rows"][0]["f"][0]["v"], json!([{"v":"3"},{"v":"2"}]));
}

#[tokio::test]
async fn nested_scalar_update_preserves_order_and_counts_rows() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    assert_eq!(
        query(&app, "CREATE TABLE `p.d.t` AS SELECT 1 AS id, [3,1,2] AS a")
            .await
            .0,
        StatusCode::OK
    );
    let (status, body) = query(
        &app,
        "UPDATE `p.d.t` SET ( /* nested */ UPDATE a SET a = a + 10 WHERE a > 1) WHERE id=1",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["numDmlAffectedRows"], "1");
    let (status, body) = query(&app, "SELECT a FROM `p.d.t`").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"13"},{"v":"1"},{"v":"12"}])
    );
    let (status, body) = query(
        &app,
        "UPDATE `p.d.t` SET (INSERT a VALUES (7), (8)) WHERE id=1",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["numDmlAffectedRows"], "1");
    let (status, body) = query(&app, "SELECT a FROM `p.d.t`").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"13"},{"v":"1"},{"v":"12"},{"v":"7"},{"v":"8"}])
    );
}
