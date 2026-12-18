use bq_engine::Engine;
use serde_json::json;

#[test]
fn numeric_variance_uses_exact_inputs_and_sample_count() {
    let e = Engine::open(None).unwrap();
    let r=e.query("p", "SELECT VAR_POP(x) AS p, VAR_SAMP(x) AS s, STDDEV_POP(x) AS dp, STDDEV_SAMP(x) AS ds FROM UNNEST([NUMERIC '100000000000000000.1', NUMERIC '100000000000000000.2']) x", &json!({})).unwrap();
    let row = &r.rows[0];
    for (name, expected) in [
        ("p", 0.0025),
        ("s", 0.005),
        ("dp", 0.05),
        ("ds", 0.07071067811865475),
    ] {
        assert!(
            (row[name].as_f64().unwrap() - expected).abs() < 1e-14,
            "{name}: {row}"
        );
    }
    let r=e.query("p", "SELECT VAR_SAMP(x) AS s, STDDEV_SAMP(x) AS d FROM UNNEST([BIGNUMERIC '100000000000000000.1', BIGNUMERIC '100000000000000000.2']) x", &json!({})).unwrap();
    assert!((r.rows[0]["s"].as_f64().unwrap() - 0.005).abs() < 1e-14);
}

#[test]
fn population_nonfinite_and_sample_singleton() {
    let e = Engine::open(None).unwrap();
    let r=e.query("p", "SELECT IS_NAN(VAR_POP(x)) AS p, IS_NAN(STDDEV_POP(x)) AS d, VAR_SAMP(x) AS s, STDDEV_SAMP(x) AS sd FROM UNNEST([CAST('inf' AS FLOAT64)]) x", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"p":true,"d":true,"s":null,"sd":null})]);
    let r=e.query("p", "SELECT IS_NAN(STDDEV_POP(CAST('nan' AS DOUBLE))) AS n, IS_NAN(VAR_POP(CAST('-inf' AS FLOAT64))) AS i FROM UNNEST([1]) x", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"n":true,"i":true})]);
}

#[test]
fn analytic_statistics_compose_in_named_window() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT VAR_POP(x) OVER w AS p, VAR_SAMP(x) OVER w AS s, STDDEV_POP(x) OVER w AS dp, STDDEV_SAMP(x) OVER w AS ds FROM UNNEST([1.0, 2.0, 3.0]) x WINDOW w AS (ORDER BY x RANGE BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING)", &json!({})).unwrap();
    for row in r.rows {
        assert!((row["p"].as_f64().unwrap() - 2.0 / 3.0).abs() < 1e-14);
        assert_eq!(row["s"], json!(1.0));
        assert!((row["dp"].as_f64().unwrap() - (2.0_f64 / 3.0).sqrt()).abs() < 1e-14);
        assert_eq!(row["ds"], json!(1.0));
    }
}
