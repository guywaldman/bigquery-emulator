use bq_engine::Engine;
use serde_json::json;

#[test]
fn numeric_round_retains_numeric_type() {
    let engine = Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT ROUND(NUMERIC '2.45', 1) AS p, ROUND(NUMERIC '-2.45', 1) AS n, TYPEOF(ROUND(NUMERIC '2.45', 1)) AS t", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"p":"2.500000000", "n":"-2.500000000", "t":"NUMERIC"})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.schema["fields"][1]["type"], "NUMERIC");
    let r = engine.query("p", "SELECT ROUND(NUMERIC '12.5') AS a, ROUND(NUMERIC '149', -1) AS b, ROUND(CAST(NULL AS NUMERIC), 1) AS n, TYPEOF(ROUND(1.25, 1)) AS f", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":"13.000000000", "b":"150.000000000", "n":null, "f":"FLOAT64"})]
    );
    assert!(
        r.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .take(3)
            .all(|f| f["type"] == "NUMERIC")
    );
    let r = engine
        .query(
            "p",
            "SELECT ROUND(NUMERIC '9007199254740993.456789123', 2) AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":"9007199254740993.460000000"})]);
    let r = engine.query("p", "SELECT ROUND(NUMERIC '9007199254740993.456789123', n) AS v FROM UNNEST([1, 2]) n ORDER BY n", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"v":"9007199254740993.500000000"}),
            json!({"v":"9007199254740993.460000000"})
        ]
    );
    let config = json!({"queryParameters":[{"name":"n", "parameterType":{"type":"INT64"}, "parameterValue":{"value":"2"}}]});
    let r = engine
        .query(
            "p",
            "SELECT ROUND(NUMERIC '9007199254740993.456789123', @n) AS v",
            &config,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":"9007199254740993.460000000"})]);
    let r = engine.query("p", "SELECT ROUND(NUMERIC '1.25', 9223372036854775807) AS hi, ROUND(NUMERIC '1.25', -9223372036854775808) AS lo", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"hi":"1.250000000", "lo":"0.000000000"})]
    );
    let r = engine
        .query(
            "p",
            "SELECT ROUND(MIN(x), n) AS v FROM (SELECT BIGNUMERIC '1.25' x, 1 n) GROUP BY n",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["v"]["__bq_bignumeric"], "1.3");
    let max = "NUMERIC '99999999999999999999999999999.999999999'";
    assert!(
        engine
            .query("p", &format!("SELECT ROUND({max}, 0)"), &json!({}))
            .is_err()
    );
    let r = engine
        .query(
            "p",
            &format!("SELECT SAFE.ROUND({max}, 0) AS v"),
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":null})]);
    let sql = format!(
        "SELECT SAFE.ROUND(x, n) AS v FROM UNNEST([STRUCT(NUMERIC '1.2' AS x, 0 AS n), STRUCT({max} AS x, 0 AS n)]) WITH OFFSET AS i ORDER BY i"
    );
    let r = engine.query("p", &sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":"1.000000000"}), json!({"v":null})]);
}

#[test]
fn float_rounding_extremes() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT ROUND(1e-310, 308) AS v", 0.0),
        ("SELECT ROUND(1.2e-310, 310) AS v", 1e-310),
        ("SELECT ROUND(1e308, -308) AS v", 1e308),
        ("SELECT ROUND(1e308, -309) AS v", 0.0),
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.rows[0]["v"].as_f64().unwrap(), expected, "{sql}");
    }
    for sql in [
        "SELECT ROUND(1.6e308, -308)",
        "SELECT ROUND(-1.6e308, -308)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn bignumeric_abs_and_sign() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ABS(BIGNUMERIC '-1.00000000000000000000000000000000000001') AS a, SIGN(BIGNUMERIC '-0.00000000000000000000000000000000000001') AS s, ABS(-3) AS native", &json!({})).unwrap();
    assert_eq!(
        result.rows[0]["a"]["__bq_bignumeric"],
        "1.00000000000000000000000000000000000001"
    );
    assert_eq!(result.rows[0]["s"]["__bq_bignumeric"], "-1");
    assert_eq!(result.rows[0]["native"], 3);
}

#[test]
fn null_and_native_aggregates() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT SIGN(CAST(NULL AS BIGNUMERIC)) AS s, SUM(DISTINCT x) AS total, SUM(SUM(x)) OVER () AS window_total FROM (SELECT 1 AS x UNION ALL SELECT 1 AS x)", &json!({})).unwrap();
    assert!(result.rows[0]["s"].is_null());
    assert_eq!(result.rows[0]["total"], 1);
    assert_eq!(result.rows[0]["window_total"], 2);
}

#[test]
fn rounding_bignumeric() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ROUND(BIGNUMERIC '2.5') AS a, ROUND(BIGNUMERIC '2.5', 0, 'ROUND_HALF_EVEN') AS b, TRUNC(BIGNUMERIC '-1.29', 1) AS c, FLOOR(BIGNUMERIC '-1.01') AS d, CEIL(BIGNUMERIC '-1.01') AS e, CEILING(BIGNUMERIC '0.01') AS f, ROUND(1.25, 1) AS native", &json!({})).unwrap();
    for (key, value) in [
        ("a", "3"),
        ("b", "2"),
        ("c", "-1.2"),
        ("d", "-2"),
        ("e", "-1"),
        ("f", "1"),
    ] {
        assert_eq!(result.rows[0][key]["__bq_bignumeric"], value, "{key}");
    }
    assert!(engine.query("p", "SELECT ROUND(BIGNUMERIC '578960446186580977117854925043439539266.34992332820282019728792003956564819967', -39)", &json!({})).is_err());
}

#[test]
fn aggregate_bignumeric() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT SUM(x) AS s, AVG(x) AS a, MIN(x) AS lo, MAX(x) AS hi FROM (SELECT BIGNUMERIC '1.00000000000000000000000000000000000001' AS x UNION ALL SELECT BIGNUMERIC '2.00000000000000000000000000000000000001' AS x)", &json!({})).unwrap();
    for (key, value) in [
        ("s", "3.00000000000000000000000000000000000002"),
        ("a", "1.50000000000000000000000000000000000001"),
        ("lo", "1.00000000000000000000000000000000000001"),
        ("hi", "2.00000000000000000000000000000000000001"),
    ] {
        assert_eq!(result.rows[0][key]["__bq_bignumeric"], value, "{key}");
    }
}

#[test]
fn aggregate_null_and_native() {
    let engine = Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT SUM(x) AS s, AVG(x) AS a, MIN(x) AS lo, MAX(x) AS hi FROM (SELECT CAST(NULL AS BIGNUMERIC) AS x)", &json!({})).unwrap();
    for key in ["s", "a", "lo", "hi"] {
        assert!(r.rows[0][key].is_null(), "{key}");
    }
    let r = engine.query("p", "SELECT MIN(x) AS lo, MAX(x) AS hi, SUM(x) FILTER (WHERE x > 1) AS s FROM (SELECT 1 AS x UNION ALL SELECT 2 AS x)", &json!({})).unwrap();
    assert_eq!(r.rows[0]["lo"], 1);
    assert_eq!(r.rows[0]["hi"], 2);
    assert_eq!(r.rows[0]["s"], "2");
}

#[test]
fn average_extremes() {
    let engine = Engine::open(None).unwrap();
    for value in [
        "578960446186580977117854925043439539266.34992332820282019728792003956564819967",
        "-578960446186580977117854925043439539266.34992332820282019728792003956564819968",
    ] {
        let sql = format!(
            "SELECT AVG(x) AS a FROM (SELECT BIGNUMERIC '{value}' AS x UNION ALL SELECT BIGNUMERIC '{value}' AS x UNION ALL SELECT CAST(NULL AS BIGNUMERIC) AS x)"
        );
        let r = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(r.rows[0]["a"]["__bq_bignumeric"], value);
    }
}

fn scaled(value: &str) -> num_bigint::BigInt {
    use num_bigint::BigInt;
    let (negative, value) = value
        .strip_prefix('-')
        .map_or((false, value), |s| (true, s));
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let mut digits = format!("{whole}{fraction}");
    digits.push_str(&"0".repeat(38 - fraction.len()));
    let n = digits.parse::<BigInt>().unwrap();
    if negative { -n } else { n }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(32))]
    #[test]
    fn exact_aggregate_and_rounding(values in proptest::collection::vec(-100_000i64..100_000, 1..8), places in 0u32..2) {
        use num_bigint::BigInt;
        let engine = crate::read_only_engine();
        let rows = values.iter().map(|v| format!("SELECT BIGNUMERIC '{}.{:02}' AS x", v / 100, v.abs() % 100).replace("BIGNUMERIC '0.", if *v < 0 { "BIGNUMERIC '-0." } else { "BIGNUMERIC '0." })).collect::<Vec<_>>().join(" UNION ALL ");
        let sql = format!("SELECT SUM(x) AS s, AVG(x) AS a, MIN(x) AS lo, MAX(x) AS hi FROM ({rows})");
        let result = engine.query("p", &sql, &json!({})).unwrap();
        let get = |key: &str| scaled(result.rows[0][key]["__bq_bignumeric"].as_str().unwrap());
        let unit = BigInt::from(10u8).pow(36);
        let sum = values.iter().sum::<i64>();
        proptest::prop_assert_eq!(get("s"), BigInt::from(sum) * &unit);
        proptest::prop_assert_eq!(get("lo"), BigInt::from(*values.iter().min().unwrap()) * &unit);
        proptest::prop_assert_eq!(get("hi"), BigInt::from(*values.iter().max().unwrap()) * &unit);
        let numerator = BigInt::from(sum) * &unit;
        let count = BigInt::from(values.len());
        let mut avg = &numerator / &count;
        if (&numerator % &count).magnitude() * 2u8 >= *count.magnitude() { avg += if sum < 0 { -1 } else { 1 }; }
        proptest::prop_assert_eq!(get("a"), avg);
        let v = *values.iter().min().unwrap();
        let divisor = if places == 0 { 100 } else { 10 };
        let mut q = v / divisor;
        let r = (v % divisor).abs();
        if r * 2 > divisor || (r * 2 == divisor && q % 2 != 0) { q += v.signum(); }
        let literal = format!("{}{}.{:02}", if v < 0 { "-" } else { "" }, v.abs() / 100, v.abs() % 100);
        let rounded = engine.query("p", &format!("SELECT ROUND(BIGNUMERIC '{literal}', {places}, 'ROUND_HALF_EVEN') AS r"), &json!({})).unwrap();
        proptest::prop_assert_eq!(scaled(rounded.rows[0]["r"]["__bq_bignumeric"].as_str().unwrap()), BigInt::from(q * divisor) * unit);
    }
}

#[test]
fn round_aggregate() {
    let engine = Engine::open(None).unwrap();
    let r = engine
        .query(
            "p",
            "SELECT ROUND(MIN(x), 1) AS r FROM (SELECT BIGNUMERIC '1.25' AS x)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["r"]["__bq_bignumeric"], "1.3");
}

#[test]
fn distinct_bignumeric() {
    let engine = Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT SUM(DISTINCT x) AS s, AVG(DISTINCT x) AS a, MIN(DISTINCT x) AS lo, MAX(DISTINCT x) AS hi FROM (SELECT BIGNUMERIC '1' AS x UNION ALL SELECT BIGNUMERIC '1' AS x UNION ALL SELECT BIGNUMERIC '2' AS x)", &json!({})).unwrap();
    for (key, value) in [("s", "3"), ("a", "1.5"), ("lo", "1"), ("hi", "2")] {
        assert_eq!(r.rows[0][key]["__bq_bignumeric"], value);
    }
}

#[test]
fn negative_ties() {
    let engine = Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT ROUND(BIGNUMERIC '-2.5') AS away, ROUND(BIGNUMERIC '-2.5', 0, 'ROUND_HALF_EVEN') AS even, AVG(x) AS a FROM (SELECT BIGNUMERIC '-0.00000000000000000000000000000000000001' AS x UNION ALL SELECT BIGNUMERIC '0' AS x)", &json!({})).unwrap();
    for (key, value) in [
        ("away", "-3"),
        ("even", "-2"),
        ("a", "-0.00000000000000000000000000000000000001"),
    ] {
        assert_eq!(r.rows[0][key]["__bq_bignumeric"], value);
    }
}

#[test]
fn numeric_literal_aliases() {
    let engine = Engine::open(None).unwrap();
    for ty in ["NUMERIC", "DECIMAL"] {
        let sql = format!("SELECT CAST('1.01' AS BIGNUMERIC) = {ty} '1.01' AS eq");
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows[0]["eq"], true, "{ty}");
    }
}

#[test]
fn projected_bignumeric_order() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT x FROM UNNEST([BIGNUMERIC '10', BIGNUMERIC '-2', BIGNUMERIC '2']) AS x ORDER BY x LIMIT 2";
    let r = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0]["x"]["__bq_bignumeric"], "-2");
    assert_eq!(r.rows[1]["x"]["__bq_bignumeric"], "2");
    let r = engine.query("p", "SELECT x AS n FROM UNNEST([BIGNUMERIC '10', BIGNUMERIC '-2', BIGNUMERIC '2']) AS x ORDER BY n DESC LIMIT 1", &json!({})).unwrap();
    assert_eq!(r.rows[0]["n"]["__bq_bignumeric"], "10");
    let r = engine
        .query(
            "p",
            "SELECT x FROM UNNEST([2, 10, -2]) AS x ORDER BY x DESC LIMIT 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["x"], 10);
}

#[test]
fn bignumeric_computed_order_is_numeric() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT x FROM UNNEST([BIGNUMERIC '222', BIGNUMERIC '-1000.0000000000000000001', BIGNUMERIC '3', BIGNUMERIC '-123456789.1234567890123456789']) AS x ORDER BY x * 2 DESC", &json!({})).unwrap();
    let values: Vec<_> = r
        .rows
        .iter()
        .map(|row| row["x"]["__bq_bignumeric"].as_str().unwrap())
        .collect();
    assert_eq!(
        values,
        [
            "222",
            "3",
            "-1000.0000000000000000001",
            "-123456789.1234567890123456789"
        ]
    );
    for op in ["+", "-", "*", "/"] {
        let sql = format!(
            "SELECT x FROM UNNEST([BIGNUMERIC '10', BIGNUMERIC '-2', BIGNUMERIC '3']) AS x ORDER BY x {op} 2 ASC"
        );
        let r = e.query("p", &sql, &json!({})).unwrap();
        let values: Vec<_> = r
            .rows
            .iter()
            .map(|row| row["x"]["__bq_bignumeric"].as_str().unwrap())
            .collect();
        assert_eq!(values, ["-2", "3", "10"], "{op}");
    }
}

#[test]
fn bignumeric_order_inside_array_subquery_is_numeric() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT BIGNUMERIC '222' AS x UNION ALL SELECT BIGNUMERIC '3' UNION ALL SELECT BIGNUMERIC '-1000' UNION ALL SELECT BIGNUMERIC '-123456789'", &json!({})).unwrap();
    let r = e
        .query(
            "p",
            "SELECT * FROM UNNEST(ARRAY(SELECT x FROM `p.d.t` ORDER BY x ASC)) x WITH OFFSET pos",
            &json!({}),
        )
        .unwrap();
    let values: Vec<_> = r
        .rows
        .iter()
        .map(|row| row["x"]["__bq_bignumeric"].as_str().unwrap())
        .collect();
    assert_eq!(values, ["-123456789", "-1000", "3", "222"]);
    assert_eq!(
        r.rows
            .iter()
            .map(|row| row["pos"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );
}

#[test]
fn math_domain_and_safe_calls() {
    let engine = Engine::open(None).unwrap();
    for sql in [
        "SELECT SQRT(-1)",
        "SELECT LN(0)",
        "SELECT LOG(-1)",
        "SELECT LOG(2, 1)",
        "SELECT ACOS(2)",
        "SELECT ATANH(1)",
    ] {
        assert_eq!(
            engine
                .query("p", sql, &json!({}))
                .err()
                .unwrap()
                .to_string(),
            "Mathematical function domain error",
            "{sql}"
        );
    }
    for sql in [
        "SELECT SAFE.SQRT(-1) AS x",
        "SELECT SAFE.LN(0) AS x",
        "SELECT SAFE.LOG(2, 1) AS x",
        "SELECT SQRT(NULL) AS x",
    ] {
        assert!(
            engine
                .query("p", sql, &json!({}))
                .unwrap_or_else(|e| panic!("{sql}: {e}"))
                .rows[0]["x"]
                .is_null(),
            "{sql}"
        );
    }
}

#[test]
fn math_preserves_special_float_values() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT IS_NAN(SQRT(CAST('NaN' AS FLOAT64))) AS n, IS_INF(LN(CAST('Infinity' AS FLOAT64))) AS i", &json!({})).unwrap();
    assert_eq!(result.rows[0]["n"], true);
    assert_eq!(result.rows[0]["i"], true);
}

#[test]
fn math_binary_nulls_and_overflow() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT LOG(NULL, 1) AS x",
        "SELECT LOG(-1, NULL) AS x",
        "SELECT POW(0, NULL) AS x",
        "SELECT SAFE.EXP(1000) AS x",
        "SELECT SAFE.POW(-1, 0.5) AS x",
    ] {
        assert!(
            e.query("p", sql, &json!({}))
                .unwrap_or_else(|err| panic!("{sql}: {err}"))
                .rows[0]["x"]
                .is_null(),
            "{sql}"
        );
    }
    for sql in ["SELECT EXP(1000)", "SELECT POW(-1, 0.5)", "SELECT LOG10(0)"] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let r = e.query("p", "SELECT LOG(8, 2) AS x", &json!({})).unwrap();
    assert_eq!(r.rows[0]["x"], 3.0);
}

#[test]
fn float_overflow_and_safe_arithmetic() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT 1e308 * 2",
        "SELECT 1e308 + 1e308",
        "SELECT 1e308 / 0.1",
        "SELECT 1e308 * NUMERIC '2'",
    ] {
        assert_eq!(
            e.query("p", sql, &json!({})).err().unwrap().to_string(),
            "Floating point overflow",
            "{sql}"
        );
    }
    for sql in [
        "SELECT SAFE_MULTIPLY(1e308, 2) AS x",
        "SELECT SAFE_ADD(1e308, 1e308) AS x",
        "SELECT SAFE_DIVIDE(1e308, 0.1) AS x",
    ] {
        assert!(
            e.query("p", sql, &json!({})).unwrap().rows[0]["x"].is_null(),
            "{sql}"
        );
    }
    let r = e.query("p", "SELECT IS_INF(IEEE_DIVIDE(1,0)) AS a, IS_INF(CAST('inf' AS FLOAT64) + 1) AS b, IS_NAN(CAST('nan' AS FLOAT64) * 2) AS c", &json!({})).unwrap();
    assert_eq!(r.rows[0]["a"], true);
    assert_eq!(r.rows[0]["b"], true);
    assert_eq!(r.rows[0]["c"], true);
    for sql in [
        "SELECT SAFE_ADD(RAND(), 1.0) AS x",
        "SELECT x + 1e0 AS x FROM UNNEST([1e0, 2e0]) AS x",
    ] {
        e.query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
    }
}

#[test]
fn arithmetic_evaluates_per_row() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT COUNT(DISTINCT RAND() * 2e0) AS n FROM UNNEST(GENERATE_ARRAY(1,100))",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["n"], 100);
    let r = e
        .query(
            "p",
            "SELECT SUM(x * 2e0) AS n FROM (SELECT 1e0 AS x UNION ALL SELECT 2e0)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["n"], 6.0);
    let r = e
        .query(
            "p",
            "SELECT a.x * 2e0 AS n FROM (SELECT 1e0 AS x) a JOIN (SELECT 1e0 AS x) b ON a.x = b.x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["n"], 2.0);
}

#[test]
fn arithmetic_preserves_numeric_types() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT 1 + 2 AS i, NUMERIC '0.1' + NUMERIC '0.2' AS d, DATE '2024-01-01' + INTERVAL 1 DAY AS t", &json!({})).unwrap();
    assert_eq!(r.rows[0]["i"], 3);
    assert_eq!(r.rows[0]["d"], "0.300000000");
}

#[test]
fn nested_order_leaves_session_and_cte_scopes_intact() {
    let e = Engine::open(None).unwrap();
    e.create_session("p", "s").unwrap();
    let session = json!({"__sessionId":"s"});
    e.query(
        "p",
        "CREATE TEMP TABLE t (x INT64) AS SELECT 2 AS x",
        &session,
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "WITH c AS (SELECT x FROM t) SELECT * FROM UNNEST(ARRAY(SELECT x FROM c ORDER BY x)) x",
            &session,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":2})]);
    assert_eq!(
        e.query("p", "SELECT x FROM t", &session).unwrap().rows,
        vec![json!({"x":2})]
    );
}
