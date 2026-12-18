use serde_json::json;

#[test]
fn incompatible_literal_types() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for sql in [
        "SELECT 1 + '2'",
        "SELECT '2' + 1",
        "SELECT 1 = '1'",
        "SELECT IF(TRUE, 1, 'abc')",
        "SELECT COALESCE(NULL, 1, '2')",
        "SELECT NULLIF(1, '2')",
        "SELECT IFNULL('1', 2)",
        "SELECT [1, '2']",
        "SELECT 1 UNION ALL SELECT 'x'",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    for sql in [
        "SELECT 1 + CAST('2' AS INT64)",
        "SELECT 'x' -- 1 example",
        "SELECT 'x' /* 1 */",
        "SELECT DATE '2024-01-01' + 1",
        "SELECT CAST(1 AS STRING) = '1'",
        "SELECT IF(TRUE, inf, 'x') FROM (SELECT 'x' AS inf)",
        "SELECT IF(TRUE, 1, NULL)",
        "SELECT DATE '2020-01-01' = '2020-01-01'",
        "SELECT [1, NULL]",
        "SELECT 1 UNION ALL SELECT NULL",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_ok(), "{sql}");
    }
}

#[test]
fn union_aliased_literals() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let r = engine
        .query(
            "p",
            "SELECT BIGNUMERIC '0.05' AS x, 1 AS y UNION ALL SELECT 1, 2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["x"]["__bq_bignumeric"], "0.05");
    assert_eq!(r.rows[1]["x"]["__bq_bignumeric"], "1");
    assert!(
        engine
            .query("p", "SELECT 'x' AS x UNION ALL SELECT 2 AS x", &json!({}))
            .is_err()
    );
    assert!(
        engine
            .query("p", "SELECT 1 a, 'x' b UNION ALL SELECT 2, 3", &json!({}))
            .is_err()
    );
    let r = engine
        .query(
            "p",
            "SELECT 1 x UNION ALL SELECT BIGNUMERIC '0.05' UNION ALL SELECT 2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[2]["x"]["__bq_bignumeric"], "2");
}

#[test]
fn null_arithmetic_uses_the_common_numeric_type() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, typ) in [
        ("NULL", "INT64"),
        ("NULL + NULL", "INT64"),
        ("1 + NULL", "INT64"),
        ("NULL + 1.5", "FLOAT64"),
        ("1.5 + NULL", "FLOAT64"),
        ("1 / NULL", "FLOAT64"),
        ("NULL / 2", "FLOAT64"),
        ("NULL - 3", "INT64"),
        ("NULL * 0", "INT64"),
        ("NUMERIC '1' + NULL", "NUMERIC"),
        ("BIGNUMERIC '1' + NULL", "BIGNUMERIC"),
    ] {
        let sql = format!("SELECT TYPEOF({expr}) AS kind, ({expr}) IS NULL AS missing");
        let r = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|err| panic!("{expr}: {err}"));
        assert_eq!(r.rows[0], json!({"kind":typ,"missing":true}), "{expr}");
    }
}
