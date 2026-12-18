use bq_engine::Engine;
use serde_json::json;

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
    assert_eq!(result.rows[0]["total"], "1");
    assert_eq!(result.rows[0]["window_total"], "2");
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
        let engine = Engine::open(None).unwrap();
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
