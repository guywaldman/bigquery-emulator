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
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE d.t AS SELECT i FROM range(10000) r(i)",
            &json!({}),
        )
        .unwrap();
    engine
        .query("p", "CREATE INDEX ix ON d.t(i)", &json!({}))
        .unwrap();
    for (sql, expected) in [
        (
            "EXPLAIN ANALYZE SELECT * FROM d.t a JOIN d.t b ON eq(a.i,b.i)",
            "HASH_JOIN",
        ),
        (
            "EXPLAIN ANALYZE SELECT * FROM d.t WHERE eq(i,4::BIGINT)",
            "INDEX_SCAN",
        ),
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        let plan = serde_json::to_string(&result.rows).unwrap();
        assert!(
            plan.to_ascii_uppercase()
                .replace(' ', "_")
                .contains(expected),
            "{plan}"
        );
    }
}

#[test]
fn comparison_operands_with_case_and_string_literal() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for sql in [
        "WITH q AS (SELECT JSON '1' AS j) SELECT j = '1' FROM q",
        "WITH q AS (SELECT JSON '1' AS j) SELECT '1' = j FROM q",
        "WITH q AS (SELECT JSON '1' AS j) SELECT 1 = CASE WHEN j = '1' THEN 1 ELSE 0 END FROM q",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    for sql in [
        "SELECT CASE WHEN TRUE THEN STRUCT(1 AS x, NULL AS y) ELSE STRUCT(2 AS x, NULL AS y) END = STRUCT(1 AS x, NULL AS y) AS v",
        "SELECT STRUCT(1 AS x, NULL AS y) = CASE WHEN TRUE THEN STRUCT(1 AS x, NULL AS y) ELSE STRUCT(2 AS x, NULL AS y) END AS v",
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert!(result.rows[0]["v"].is_null(), "{sql}");
    }
}

#[test]
fn dml_where_comparisons() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE `p.d.t` AS SELECT JSON '1' AS j, 1 AS id",
            &json!({}),
        )
        .unwrap();
    for sql in [
        "UPDATE `p.d.t` SET id = 2 WHERE j = '1'",
        "DELETE FROM `p.d.t` WHERE j = '1'",
        "INSERT INTO `p.d.t` SELECT j, id FROM `p.d.t` WHERE j = '1'",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let rows = engine
        .query("p", "SELECT id FROM `p.d.t`", &json!({}))
        .unwrap()
        .rows;
    assert_eq!(rows[0]["id"], 1);
}

#[test]
fn anonymous_struct_fields_and_parenthesized_comparisons() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT STRUCT(1, NULL) = (STRUCT(1, NULL)) AS v, STRUCT(3.125, TRUE)[OFFSET(0)] AS x, STRUCT(3.125, TRUE)[ORDINAL(2)] AS y", &json!({})).unwrap();
    assert!(result.rows[0]["v"].is_null());
    assert_eq!(result.rows[0]["x"], json!(3.125));
    assert_eq!(result.rows[0]["y"], true);
}

#[test]
fn typed_struct_constructor() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT STRUCT<x INT64, STRING>(1, 'hi') = STRUCT<INT64, y STRING>(1, 'hi') AS v, STRUCT<INT64, BOOL>(3, TRUE)[ORDINAL(2)] AS b", &json!({})).unwrap();
    assert_eq!(result.rows[0]["v"], true);
    assert_eq!(result.rows[0]["b"], true);
    let result = engine
        .query(
            "p",
            "SELECT CAST(NULL AS STRUCT<DOUBLE>) = STRUCT<FLOAT64>(1) AS v",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["v"].is_null());
}

#[test]
fn typed_null_struct_positional_access() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT CAST(NULL AS STRUCT<FLOAT64>)[OFFSET(0)] AS v",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["v"].is_null());
}

#[test]
fn typed_array_cast() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT CAST(NULL AS ARRAY<NUMERIC(5,0)>) AS a",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["a"].is_null());
}

#[test]
fn duplicate_struct_fields_are_positional_and_ambiguous_by_name() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT STRUCT(1 AS x, 2 AS x)[OFFSET(0)] AS a, STRUCT(1 AS x, 2 AS x)[OFFSET(1)] AS b",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["a"], 1);
    assert_eq!(result.rows[0]["b"], 2);
    assert!(
        engine
            .query("p", "SELECT STRUCT(1 AS x, 2 AS x).x", &json!({}))
            .is_err()
    );
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(12))]
    #[test]
    fn generated_struct_comparison_contexts(
        a in proptest::option::of(-5i32..5), b in proptest::option::of(-5i32..5),
        x in proptest::option::of(proptest::bool::ANY), y in proptest::option::of(proptest::bool::ANY),
        float_left in proptest::bool::ANY,
    ) {
        let engine = bq_engine::Engine::open(None).unwrap();
        let num = |v: Option<i32>, ty: &str| format!("CAST({} AS {ty})", v.map_or("NULL".into(), |n| n.to_string()));
        let boolean = |v: Option<bool>| v.map_or("NULL".into(), |v| v.to_string());
        let left = format!("STRUCT({} AS a, STRUCT({} AS v) AS n)", num(a, if float_left { "FLOAT64" } else { "INT64" }), boolean(x));
        let right = format!("STRUCT({} AS b, STRUCT({} AS w) AS m)", num(b, if float_left { "INT64" } else { "FLOAT64" }), boolean(y));
        let expected = if matches!((a,b), (Some(l),Some(r)) if l != r) || matches!((x,y), (Some(l),Some(r)) if l != r) {
            json!(false)
        } else if a.is_none() || b.is_none() || x.is_none() || y.is_none() { json!(null) } else { json!(true) };
        for expression in ["l = r", "r = l", "CASE WHEN TRUE THEN l ELSE l END = r", "l = CASE WHEN TRUE THEN r ELSE r END"] {
            let sql = format!("WITH q AS (SELECT {left} AS l, {right} AS r) SELECT {expression} AS v FROM q");
            let result = engine.query("p", &sql, &json!({})).unwrap_or_else(|e| panic!("{sql}: {e}"));
            proptest::prop_assert_eq!(&result.rows[0]["v"], &expected, "{}", sql);
        }
        let predicate = format!("SELECT 1 AS v FROM (SELECT {left} AS l, {right} AS r) q WHERE l = r");
        let rows = engine.query("p", &predicate, &json!({})).unwrap().rows;
        proptest::prop_assert_eq!(rows.len(), usize::from(expected == json!(true)));
        engine.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}})).unwrap();
        engine.query("p", "CREATE TABLE `p.d.t` (v INT64)", &json!({})).unwrap();
        engine.query("p", &format!("INSERT INTO `p.d.t` {predicate}"), &json!({})).unwrap();
        let rows = engine.query("p", "SELECT v FROM `p.d.t`", &json!({})).unwrap().rows;
        proptest::prop_assert_eq!(rows.len(), usize::from(expected == json!(true)));
    }
}

#[test]
fn case_struct_branches_with_different_field_names() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH q AS (SELECT STRUCT(CAST(NULL AS INT64) AS a, STRUCT(NULL AS v) AS n) AS l, STRUCT(CAST(NULL AS FLOAT64) AS b, STRUCT(NULL AS w) AS m) AS r) SELECT CASE WHEN TRUE THEN l ELSE r END = r AS v FROM q";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert!(result.rows[0]["v"].is_null());
}

#[test]
fn numeric_literal_and_bignumeric_comparisons() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for sql in [
        "WITH q AS (SELECT JSON '1' AS j) SELECT j = 1 FROM q",
        "WITH q AS (SELECT JSON '1' AS j) SELECT 1 < j FROM q",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    for sql in [
        "WITH q AS (SELECT CAST('1.5' AS BIGNUMERIC) AS n) SELECT n > 1 AS v FROM q",
        "WITH q AS (SELECT CAST('1.5' AS BIGNUMERIC) AS n) SELECT 1 < n AS v FROM q",
        "WITH q AS (SELECT CAST('1.5' AS BIGNUMERIC) AS n) SELECT n = CAST('1.5' AS NUMERIC) AS v FROM q",
        "WITH q AS (SELECT CAST('1.5' AS BIGNUMERIC) AS n) SELECT CAST('1.4' AS NUMERIC) < n AS v FROM q",
        "WITH q AS (SELECT CAST('1.5' AS BIGNUMERIC) AS n) SELECT n = CAST(1.5 AS FLOAT64) AS v FROM q",
        "WITH q AS (SELECT CAST('1.5' AS BIGNUMERIC) AS n) SELECT CAST(1.4 AS FLOAT64) < n AS v FROM q",
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["v"], true, "{sql}");
    }
}

#[test]
fn fractional_scalar_literal_comparisons() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "SELECT 1.5 = 2 AS a, 1.5 = 1 AS b, 1.5 > 1 AS c, 1.5 < 2 AS d, 1 = 1.5 AS e";
    let result = engine.query("p", sql, &json!({})).unwrap();
    for name in ["a", "b", "e"] {
        assert_eq!(result.rows[0][name], false, "{name}");
    }
    for name in ["c", "d"] {
        assert_eq!(result.rows[0][name], true, "{name}");
    }
}

#[test]
fn nested_typed_struct_comparisons() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT STRUCT<s STRUCT<a INT64>>(STRUCT(1 AS a)) = STRUCT<t STRUCT<b INT64>>(STRUCT(1 AS b)) AS v",
            json!(true),
        ),
        (
            "SELECT STRUCT<s STRUCT<a INT64>>(STRUCT(NULL AS a)) = STRUCT<t STRUCT<b INT64>>(STRUCT(1 AS b)) AS v",
            json!(null),
        ),
        (
            "SELECT CAST(NULL AS STRUCT<s STRUCT<a INT64>>) = STRUCT<t STRUCT<b INT64>>(STRUCT(1 AS b)) AS v",
            json!(null),
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
}

#[test]
fn aggregate_and_window_numeric_comparisons() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 'a' AS k, 1 AS n UNION ALL SELECT 'a', 4 UNION ALL SELECT 'b', 2) SELECT k,n FROM t QUALIFY ROW_NUMBER() OVER(PARTITION BY k ORDER BY n DESC)=1 ORDER BY k";
    let result = engine
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    assert_eq!(result.rows.len(), 2);
    for sql in [
        "WITH t AS (SELECT 'a' AS k, 1 AS n UNION ALL SELECT 'a', 4 UNION ALL SELECT 'b', 2) SELECT k FROM t GROUP BY k HAVING SUM(n)>3 ORDER BY k",
        "WITH t AS (SELECT 'a' AS k, CAST('1.5' AS BIGNUMERIC) AS n UNION ALL SELECT 'a', CAST('2.5' AS BIGNUMERIC) UNION ALL SELECT 'b', CAST('2' AS BIGNUMERIC)) SELECT k FROM t GROUP BY k HAVING SUM(n)>3 ORDER BY k",
        "WITH t AS (SELECT 'a' AS k, CAST(1.5 AS FLOAT64) AS n UNION ALL SELECT 'a', CAST(2.5 AS FLOAT64) UNION ALL SELECT 'b', CAST(2 AS FLOAT64)) SELECT k FROM t GROUP BY k HAVING SUM(n)>3 ORDER BY k",
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows.len(), 1, "{sql}");
        assert_eq!(result.rows[0]["k"], "a");
    }
}

#[test]
fn aggregate_comparison_parameters_in_both_orders() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (ty, value) in [("INT64", "3"), ("BIGNUMERIC", "3.1")] {
        let config = json!({"queryParameters":[{"name":"n","parameterType":{"type":ty},"parameterValue":{"value":value}}]});
        for sql in ["SELECT SUM(@n) > 2 AS v", "SELECT 2 < SUM(@n) AS v"] {
            let result = engine
                .query("p", sql, &config)
                .unwrap_or_else(|e| panic!("{sql} {ty}: {e}"));
            assert_eq!(result.rows[0]["v"], true);
        }
    }
}

#[test]
fn structured_membership_and_between() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT STRUCT(1 AS a, 2 AS b) IN (STRUCT(1 AS c, 2 AS d)) AS v",
            json!(true),
        ),
        (
            "SELECT STRUCT(NULL AS a, 2 AS b) IN (STRUCT(NULL AS c, 2 AS d)) AS v",
            json!(null),
        ),
        ("SELECT BIGNUMERIC '1' IN (1,2) AS v", json!(true)),
        ("SELECT BIGNUMERIC '1' BETWEEN 0 AND 2 AS v", json!(true)),
        (
            "SELECT 2 BETWEEN BIGNUMERIC '1' AND BIGNUMERIC '3' AS v",
            json!(true),
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
}

#[test]
fn bignumeric_arithmetic_comparison() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine
        .query("p", "SELECT CAST('2' AS BIGNUMERIC)+1 > 2 AS v", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["v"], true);
}
