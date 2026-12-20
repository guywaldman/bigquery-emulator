use bq_engine::Engine;
use serde_json::json;

#[test]
fn iferror_in_having_keeps_group_scope_and_fallback_semantics() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT MAX(b) AS v FROM (SELECT 0 AS a, 0 AS b UNION ALL SELECT 1, 10 UNION ALL SELECT 2, 20) GROUP BY a HAVING IFERROR(a + 1/a, 0) >= 0 ORDER BY v";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":0}), json!({"v":10}), json!({"v":20})]
    );
    let sql = "SELECT a FROM UNNEST([0, 1]) a GROUP BY a HAVING IFERROR(IFERROR(a/0, a), -1) >= 0 ORDER BY a";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":0}), json!({"a":1})]
    );
    let sql = "SELECT a FROM UNNEST([1]) a GROUP BY a HAVING IFERROR(a/0, a/0) > 0";
    assert!(e.query("p", sql, &json!({})).is_err());
}

#[test]
fn time_zone_casts_work_inside_error_handlers_and_distinct_aggregation() {
    let engine = Engine::open(None).unwrap();
    let config =
        json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let result = engine.query("p", "SELECT IFERROR(CAST('a' AS DATE), NULL) AS a, ISERROR(CAST('a' AS DATE)) AS b, ISERROR(ISERROR(CAST('inner' AS DATE))) AS c, NULLIFERROR(NULLIFERROR(CAST('inner' AS DATE))) AS d, CAST(TIMESTAMP '2024-01-01 01:00:00+00' AS DATE) AS local_date", &config).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":null,"b":true,"c":false,"d":null,"local_date":"2023-12-31"})]
    );
    let result = engine.query("p", "SELECT STRING_AGG(DISTINCT 'a', ',' ORDER BY CAST('a' AS STRING)) AS s FROM (SELECT 1 AS x)", &config).unwrap();
    assert_eq!(result.rows, vec![json!({"s":"a"})]);
    let result = engine.query("p", "SELECT STRING_AGG(v, '' ORDER BY CAST('' AS STRING), x) AS s FROM UNNEST([STRUCT('b' AS v, 2 AS x), ('a', 1)])", &config).unwrap();
    assert_eq!(result.rows, vec![json!({"s":"ab"})]);
}

#[test]
fn catches_errors_but_preserves_null() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT IFERROR(CAST('bad' AS INT64), 7) AS a, IFERROR(CAST(NULL AS INT64), 7) AS b, IFERROR(3, 7) AS c", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":7,"b":null,"c":3})]);
    let result = engine
        .query(
            "p",
            "SELECT NULLIFERROR(CAST('bad' AS INT64)) AS a, NULLIFERROR(3) AS b",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"a":null,"b":3})]);
    let result = engine
        .query(
            "p",
            "SELECT IFERROR(1/0, 7) AS a, NULLIFERROR(1/0) AS b, IFERROR(3/1, 1/0) AS c",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"a":7.0,"b":null,"c":3.0})]);
    let result = engine
        .query(
            "p",
            "SELECT IFERROR(x / (x - 1), 7) AS v FROM UNNEST([0, 1, 2]) AS x ORDER BY x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"v":0.0}), json!({"v":7.0}), json!({"v":2.0})]
    );
}

#[test]
fn nested_handlers_catch_only_errors_from_their_own_expression() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT x, IFERROR(IFERROR(x/0, -1), -2) a, IFERROR(IFERROR(2/0, x/0), -2) b FROM UNNEST([0, 1, 2]) x ORDER BY x", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"x":0,"a":-1.0,"b":-2.0}),
            json!({"x":1,"a":-1.0,"b":-2.0}),
            json!({"x":2,"a":-1.0,"b":-2.0})
        ]
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT SAFE.IFERROR(x/0, x/0) FROM UNNEST([0,1]) x",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn handlers_catch_errors_in_single_expression_subqueries() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT ISERROR((SELECT 1/0 AS v)) a, NULLIFERROR((SELECT 1/0)) b, IFERROR((SELECT 1/0 AS v), 42) c, ISERROR((SELECT NULL AS v)) d, IFERROR((SELECT NULL AS v), 42) e, IFERROR((SELECT x AS v), 42) f FROM UNNEST([7]) x";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":null,"c":42.0,"d":false,"e":null,"f":7})]
    );
    assert!(
        engine
            .query("p", "SELECT (SELECT 1/0)", &json!({}))
            .is_err()
    );
}

#[test]
fn error_checks_in_having_keep_group_scope() {
    let engine = Engine::open(None).unwrap();
    let from = "FROM UNNEST([STRUCT(0 AS a, 0 AS b), STRUCT(1, 10), STRUCT(2, 20)]) GROUP BY a";
    let sql = format!("SELECT MAX(b) AS v {from} HAVING ISERROR(a + 1/a)");
    assert_eq!(
        engine.query("p", &sql, &json!({})).unwrap().rows,
        vec![json!({"v":0})]
    );
    let sql = format!("SELECT MAX(b) AS v {from} HAVING NULLIFERROR(a + 1/a) IS NULL");
    assert_eq!(
        engine.query("p", &sql, &json!({})).unwrap().rows,
        vec![json!({"v":0})]
    );
}
