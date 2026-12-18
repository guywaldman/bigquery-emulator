use serde_json::json;

#[test]
fn bignumeric_literal_supertypes() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        ("TYPEOF(IF(TRUE, 1, BIGNUMERIC '0.5'))", "BIGNUMERIC"),
        ("TYPEOF(IF(TRUE, 1.5, BIGNUMERIC '0.5'))", "FLOAT64"),
        (
            "TYPEOF(COALESCE(NULL, NUMERIC '1.5', BIGNUMERIC '2.5'))",
            "BIGNUMERIC",
        ),
        ("TYPEOF([1, BIGNUMERIC '0.5'])", "ARRAY<BIGNUMERIC>"),
        ("TYPEOF([1.5, BIGNUMERIC '0.5'])", "ARRAY<FLOAT64>"),
    ] {
        let sql = format!("SELECT {expr} AS v");
        let r = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
    }
    let result = engine
        .query(
            "p",
            "SELECT 1 UNION ALL SELECT BIGNUMERIC '0.5'",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(result.rows.len(), 2);
    let result = engine.query("p", "SELECT IF(FALSE, 1, BIGNUMERIC '0.00000000000000000000000000000000000001') AS n, IF(FALSE, 1.5, BIGNUMERIC '0.5') AS f", &json!({})).unwrap();
    assert_eq!(
        result.rows[0]["n"]["__bq_bignumeric"],
        "0.00000000000000000000000000000000000001"
    );
    assert_eq!(result.rows[0]["f"], 0.5);
}
#[test]
fn literal_types_and_arithmetic() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT TYPEOF(1)", "INT64"),
        ("SELECT TYPEOF(1.5)", "FLOAT64"),
        ("SELECT TYPEOF(NUMERIC '1.5')", "NUMERIC"),
        ("SELECT TYPEOF(BIGNUMERIC '1.5')", "BIGNUMERIC"),
        ("SELECT TYPEOF(COALESCE(1,1.5))", "FLOAT64"),
        ("SELECT TYPEOF([1,2.5])", "ARRAY<FLOAT64>"),
        ("SELECT TYPEOF(IF(TRUE,1,1.5))", "FLOAT64"),
        (
            "SELECT TYPEOF(x) FROM (SELECT 1 x UNION ALL SELECT 1.5 x) LIMIT 1",
            "FLOAT64",
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["f0_"], expected, "{sql}");
    }
    for (expr, expected) in [
        ("2147483647+1", 2147483648i64),
        ("100000*100000", 10000000000),
        ("1<<40", 1099511627776),
        ("BIT_COUNT(-1)", 64),
    ] {
        let result = engine
            .query("p", &format!("SELECT {expr} AS v"), &json!({}))
            .unwrap();
        assert_eq!(result.rows[0]["v"], expected, "{expr}");
    }
    let result = engine
        .query("p", "SELECT IF(0.1+0.2=0.3,1,0) AS v", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["v"], 0);
    let bit_count = engine
        .query(
            "p",
            "SELECT BIT_COUNT(CAST('A' AS BYTES)) AS b, BIT_COUNT(CAST(NULL AS INT64)) AS n",
            &json!({}),
        )
        .unwrap();
    assert_eq!(bit_count.rows[0]["b"], 2);
    assert!(bit_count.rows[0]["n"].is_null());
    for (expr, expected) in [
        ("CAST(2.5 AS INT64)", 3i64),
        ("CAST(-2.5 AS INT64)", -3),
        ("CAST(9007199254740993 AS INT64)", 9007199254740993),
        ("CAST(PERCENTILE_CONT(x,0.5) OVER () AS INT64)", 2),
        ("CAST(PERCENTILE_DISC(x,0.5) OVER () AS INT64)", 2),
    ] {
        let sql = format!(
            "SELECT {expr} AS v FROM (SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 3) LIMIT 1"
        );
        let result = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["v"], expected, "{expr}");
    }
}

#[test]
fn typeof_nested_and_logical_types() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expression, expected) in [
        ("STRUCT(1 AS a, 'x' AS b)", "STRUCT<a INT64, b STRING>"),
        ("[STRUCT(1 AS a)]", "ARRAY<STRUCT<a INT64>>"),
        (
            "STRUCT(STRUCT(1 AS x) AS n, [1,2] AS xs)",
            "STRUCT<n STRUCT<x INT64>, xs ARRAY<INT64>>",
        ),
        ("STRUCT(1, 'x')", "STRUCT<INT64, STRING>"),
        ("[BIGNUMERIC '1.5']", "ARRAY<BIGNUMERIC>"),
        ("STRUCT(BIGNUMERIC '1.5' AS x)", "STRUCT<x BIGNUMERIC>"),
        ("JSON '{\"x\":1}'", "JSON"),
        ("INTERVAL 1 DAY", "INTERVAL"),
        ("DATE '2020-01-01'", "DATE"),
        ("b'abc'", "BYTES"),
    ] {
        let sql = format!("SELECT TYPEOF({expression}) AS v");
        let result = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
    let config = json!({"queryParameters":[{"name":"r","parameterType":{"type":"RANGE","rangeElementType":{"type":"DATE"}},"parameterValue":{"rangeValue":{}}}]});
    let result = engine
        .query("p", "SELECT TYPEOF(@r) AS v", &config)
        .unwrap();
    assert_eq!(result.rows[0]["v"], "RANGE<DATE>");
}

#[test]
fn range_constructor_and_table_function() {
    let e = bq_engine::Engine::open(None).unwrap();
    let result = e
        .query(
            "p",
            "SELECT RANGE(DATE '2020-01-01', NULL) AS r",
            &serde_json::json!({}),
        )
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "RANGE");
    assert!(
        e.query(
            "p",
            "SELECT RANGE(DATE '2020-01-02', DATE '2020-01-01')",
            &serde_json::json!({})
        )
        .is_err()
    );
    assert!(
        e.query("p", "SELECT RANGE(1, 2)", &serde_json::json!({}))
            .is_err()
    );
    for sql in [
        "SELECT * FROM range(3)",
        "SELECT * FROM range(1, 3)",
        "SELECT * FROM range(1) a, range(1, 3) b",
        "SELECT * FROM range(1) a JOIN range(1, 3) b ON true",
        "SELECT * FROM /* comment */ range(1, 3)",
        "SELECT (SELECT COUNT(*) FROM range(2)), RANGE(DATE '2020-01-01', NULL)",
    ] {
        e.query("p", sql, &serde_json::json!({}))
            .unwrap_or_else(|error| panic!("{sql}: {error}"));
    }
}

#[test]
fn composite_interval_literal_uses_parameter_validation() {
    let e = bq_engine::Engine::open(None).unwrap();
    let result = e.query("p", "SELECT EXTRACT(MONTH FROM INTERVAL '1-2 3 4:5:6.789012' YEAR TO SECOND) AS m, EXTRACT(DAY FROM INTERVAL '1-2 3 4:5:6.789012' YEAR TO SECOND) AS d", &serde_json::json!({})).unwrap();
    assert_eq!(result.rows[0], serde_json::json!({"m":2,"d":3}));
    let result = e
        .query(
            "p",
            "SELECT EXTRACT(MICROSECOND FROM INTERVAL '1-2 3 4:5:6.789012' YEAR TO SECOND) AS us",
            &serde_json::json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["us"], 789_012);
    let result = e.query("p", "SELECT EXTRACT(MILLISECOND FROM INTERVAL '-1-2 -3 -4:5:6.789012' YEAR TO SECOND) AS ms, EXTRACT(MICROSECOND FROM INTERVAL '-1-2 -3 -4:5:6.789012' YEAR TO SECOND) AS us, EXTRACT(MILLISECOND FROM TIME '12:34:56.789012') AS time_ms, EXTRACT(MICROSECOND FROM TIMESTAMP '2020-01-01 00:00:56.789012 UTC') AS ts_us", &serde_json::json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        serde_json::json!({"ms":-789,"us":-789012,"time_ms":789,"ts_us":789012})
    );
    assert!(
        e.query(
            "p",
            "SELECT INTERVAL '1-99 3 4:5:6' YEAR TO SECOND",
            &serde_json::json!({})
        )
        .is_err()
    );
}
