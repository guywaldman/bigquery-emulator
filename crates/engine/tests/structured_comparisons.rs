use serde_json::json;

#[test]
fn structured_literals_and_subscripts() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT STRUCT(1 AS x, NULL AS y) = STRUCT(1 AS a, NULL AS b) AS n, STRUCT(1 AS x, NULL AS y) = STRUCT(2 AS a, NULL AS b) AS f, STRUCT(1 AS x) = STRUCT(1 AS y) AS t", &json!({})).unwrap();
    assert_eq!(result.rows[0]["n"], json!(null));
    assert_eq!(result.rows[0]["f"], false);
    assert_eq!(result.rows[0]["t"], true);
    assert!(
        engine
            .query("p", "/* header */ SELECT JSON '1' = JSON '1'", &json!({}))
            .is_err()
    );
    let result = engine
        .query(
            "p",
            "SELECT a[0] AS x FROM UNNEST([[10, 20]]) AS a",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["x"], 10);
}

#[test]
fn cte_columns_and_parameters() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine.query("p", "WITH x AS (SELECT STRUCT(1 AS a, NULL AS b) AS l, STRUCT(2 AS c, NULL AS d) AS r) SELECT l = r AS v FROM x", &json!({})).unwrap();
    assert_eq!(result.rows[0]["v"], false);
    let config = json!({"queryParameters":[
        {"name":"a","parameterType":{"type":"JSON"},"parameterValue":{"value":"1"}},
        {"name":"b","parameterType":{"type":"JSON"},"parameterValue":{"value":"1"}}
    ]});
    assert!(engine.query("p", "SELECT @a = @b", &config).is_err());
    let config = json!({"queryParameters":[{"name":"a","parameterType":{"type":"ARRAY","arrayType":{"type":"INT64"}},"parameterValue":{"arrayValues":[{"value":"10"},{"value":"20"}]}}]});
    let result = engine.query("p", "SELECT @a[0] AS v", &config).unwrap();
    assert_eq!(result.rows[0]["v"], 10);
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(32))]
    #[test]
    fn nullable_nested_struct_equality(
        a in proptest::option::of(-10i32..10), b in proptest::option::of(-10i32..10),
        x in proptest::option::of(proptest::bool::ANY), y in proptest::option::of(proptest::bool::ANY),
        s in proptest::option::of("[a-c]{0,3}"), t in proptest::option::of("[a-c]{0,3}"),
    ) {
        let sql_num = |v: Option<i32>| v.map_or("NULL".into(), |v| v.to_string());
        let sql_bool = |v: Option<bool>| v.map_or("NULL".into(), |v| v.to_string());
        let sql_str = |v: &Option<String>| v.as_ref().map_or("NULL".into(), |v| format!("'{v}'"));
        let sql = format!("SELECT STRUCT({} AS n, STRUCT({} AS b, {} AS s) AS sub) = STRUCT({} AS z, STRUCT({} AS c, {} AS t) AS nested) AS v", sql_num(a), sql_bool(x), sql_str(&s), sql_num(b), sql_bool(y), sql_str(&t));
        let unequal = matches!((a,b), (Some(l),Some(r)) if l != r) || matches!((x,y), (Some(l),Some(r)) if l != r) || matches!((&s,&t), (Some(l),Some(r)) if l != r);
        let expected = if unequal { json!(false) } else if a.is_none() || b.is_none() || x.is_none() || y.is_none() || s.is_none() || t.is_none() { json!(null) } else { json!(true) };
        let engine = bq_engine::Engine::open(None).unwrap();
        let result = engine.query("p", &sql, &json!({})).unwrap();
        proptest::prop_assert_eq!(&result.rows[0]["v"], &expected);
    }

    #[test]
    fn scalar_join_and_order(a in -20i32..20, b in -20i32..20) {
        let sql = format!("SELECT l.x AS x FROM (SELECT {a} AS x UNION ALL SELECT {b} AS x) l JOIN (SELECT {a} AS y) r ON l.x = r.y ORDER BY l.x");
        let engine = bq_engine::Engine::open(None).unwrap();
        let result = engine.query("p", &sql, &json!({})).unwrap();
        proptest::prop_assert_eq!(result.rows.len(), if a == b { 2 } else { 1 });
        for row in result.rows { proptest::prop_assert_eq!(&row["x"], &json!(a)); }
    }

    #[test]
    fn json_comparisons_error(n in -100i32..100) {
        let engine = bq_engine::Engine::open(None).unwrap();
        for op in ["=", "!=", "<", ">="] {
            let sql = format!("SELECT JSON '{n}' {op} JSON '{n}'");
            proptest::prop_assert!(engine.query("p", &sql, &json!({})).is_err(), "{sql}");
        }
    }
}

#[test]
fn scalar_outer_join_and_literals() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for join in ["LEFT", "RIGHT", "FULL"] {
        let sql = format!(
            "SELECT l.x, r.y FROM (SELECT 1 AS x UNION ALL SELECT 2 AS x) l {join} JOIN (SELECT 1 AS y) r ON l.x = r.y ORDER BY l.x"
        );
        let result = engine.query("p", &sql, &json!({}));
        assert!(result.is_ok(), "{sql}: {:?}", result.err());
        let sql = format!(
            "SELECT l.x, r.y FROM (SELECT 1 AS x UNION ALL SELECT 2 AS x) l {join} JOIN (SELECT 1 AS y) r ON l.x = r.y AND l.x < r.y + 1 ORDER BY l.x"
        );
        let result = engine.query("p", &sql, &json!({}));
        assert!(result.is_ok(), "{sql}: {:?}", result.err());
    }
}

#[test]
fn parameter_literals_and_quoted_struct_columns() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[
        {"name":"j","parameterType":{"type":"JSON"},"parameterValue":{"value":"\"foo\""}},
        {"name":"x","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}
    ]});
    for sql in ["SELECT @j = 'foo'", "SELECT 'foo' = @j"] {
        assert!(engine.query("p", sql, &config).is_err(), "{sql}");
    }
    let result = engine.query("p", "SELECT @x = 1 AS v", &config).unwrap();
    assert_eq!(result.rows[0]["v"], true);
    let result = engine.query("p", "WITH q AS (SELECT STRUCT(1 AS x, NULL AS y) AS s, STRUCT(2 AS a, NULL AS b) AS t) SELECT `q`.`s` = `q`.`t` AS v FROM q", &json!({})).unwrap();
    assert_eq!(result.rows[0]["v"], false);
}

#[test]
fn typed_literals_and_case_with_parameters() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"name":"d","parameterType":{"type":"DATE"},"parameterValue":{"value":"2024-01-01"}}]});
    for sql in [
        "SELECT @d = DATE '2024-01-01' AS v",
        "SELECT DATE '2024-01-01' = @d AS v",
    ] {
        assert_eq!(engine.query("p", sql, &config).unwrap().rows[0]["v"], true);
    }
    let result = engine
        .query(
            "p",
            "SELECT 1 AS id WHERE 1 = CASE WHEN TRUE THEN 1 ELSE 2 END",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows.len(), 1);
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(8))]
    #[test]
    fn mixed_numeric_operators(a in -100i32..100, b in 1i32..100, is_null in proptest::bool::ANY) {
        let engine = bq_engine::Engine::open(None).unwrap();
        for left in ["INT64", "NUMERIC", "FLOAT64"] {
            for right in ["INT64", "NUMERIC", "FLOAT64"] {
                for (x, y) in [(a, b), (b, a)] {
                    if y == 0 { continue; }
                    let lhs = if is_null { format!("CAST(NULL AS {left})") } else { format!("CAST({x} AS {left})") };
                    let rhs = format!("CAST({y} AS {right})");
                    let sql = format!("SELECT CAST({lhs} + {rhs} AS FLOAT64) AS a, CAST({lhs} - {rhs} AS FLOAT64) AS s, CAST({lhs} * {rhs} AS FLOAT64) AS m, CAST({lhs} / {rhs} AS FLOAT64) AS d, {lhs} = {rhs} AS eq, {lhs} < {rhs} AS lt");
                    let result = engine.query("p", &sql, &json!({})).unwrap_or_else(|e| panic!("{sql}: {e}"));
                    let row = &result.rows[0];
                    if is_null {
                        for name in ["a", "s", "m", "d", "eq", "lt"] { proptest::prop_assert!(row[name].is_null(), "{sql}: {}", row[name]); }
                    } else {
                        for (name, expected) in [("a", (x + y) as f64), ("s", (x - y) as f64), ("m", (x * y) as f64), ("d", x as f64 / y as f64)] {
                            let actual = row[name].as_f64().unwrap();
                            proptest::prop_assert!((actual - expected).abs() < 1e-6, "{sql}: {name}={actual}, expected {expected}");
                        }
                        proptest::prop_assert_eq!(&row["eq"], &json!(x == y));
                        proptest::prop_assert_eq!(&row["lt"], &json!(x < y));
                    }
                }
            }
        }
    }

    #[test]
    fn day_intervals_across_temporal_types(days in -300i32..300) {
        let engine = bq_engine::Engine::open(None).unwrap();
        let sql = format!("SELECT DATE_DIFF(DATE '2020-01-01' + INTERVAL {days} DAY, DATE '2020-01-01', DAY) AS d, DATETIME_DIFF(DATETIME '2020-01-01 12:00:00' + INTERVAL {days} DAY, DATETIME '2020-01-01 12:00:00', DAY) AS dt, TIMESTAMP_DIFF(TIMESTAMP '2020-01-01 12:00:00+00' + INTERVAL {days} DAY, TIMESTAMP '2020-01-01 12:00:00+00', DAY) AS ts");
        let result = engine.query("p", &sql, &json!({})).unwrap_or_else(|e| panic!("{sql}: {e}"));
        for name in ["d", "dt", "ts"] { proptest::prop_assert_eq!(&result.rows[0][name], &json!(days)); }
    }
}

#[test]
fn negative_intervals_preserve_comments() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "SELECT DATE_DIFF(DATE '2020-01-01' + INTERVAL /*keep*/ -1 DAY, DATE '2020-01-01', DAY) AS d, TIMESTAMP_DIFF(TIMESTAMP '2020-01-01 00:00:00+00' + INTERVAL -2 HOUR, TIMESTAMP '2020-01-01 00:00:00+00', HOUR) AS h";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["d"], -1);
    assert_eq!(result.rows[0]["h"], -2);
}

#[test]
fn scalar_comparison_plans_use_hash_join_and_index_scan() {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    conn.execute_batch(include_str!("../src/bignumeric.sql"))
        .unwrap();
    conn.execute_batch(include_str!("../src/operators.sql"))
        .unwrap();
    conn.execute_batch(
        "CREATE TABLE t AS SELECT i FROM range(10000) r(i); CREATE INDEX ix ON t(i);",
    )
    .unwrap();
    for (sql, expected) in [
        (
            "EXPLAIN ANALYZE SELECT * FROM t a JOIN t b ON bq_internal.eq(a.i,b.i)",
            "HASH_JOIN",
        ),
        (
            "EXPLAIN ANALYZE SELECT * FROM t WHERE bq_internal.eq(i,4::BIGINT)",
            "INDEX_SCAN",
        ),
    ] {
        let mut statement = conn.prepare(sql).unwrap();
        let plan: String = statement
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.to_ascii_uppercase()
                .replace(' ', "_")
                .contains(expected),
            "{plan}"
        );
    }
}
