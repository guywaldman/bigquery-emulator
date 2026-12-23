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

#[test]
fn decimal_covariance_and_correlation_use_exact_complete_pairs() {
    let e = Engine::open(None).unwrap();
    for ty in ["NUMERIC", "BIGNUMERIC"] {
        let sql = format!(
            "SELECT COVAR_POP(x,y) p, COVAR_SAMP(x,y) s, CORR(x,y) c FROM UNNEST([STRUCT({ty} '9007199254740992' AS x, {ty} '2' AS y), STRUCT({ty} '9007199254740994' AS x, {ty} '4' AS y), STRUCT(CAST(NULL AS {ty}) AS x, {ty} '100' AS y)])"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        let row = &result.rows[0];
        assert_eq!(row["p"], json!(1.0), "{ty}");
        assert_eq!(row["s"], json!(2.0), "{ty}");
        assert!(
            (row["c"].as_f64().unwrap() - 1.0).abs() < 1e-15,
            "{ty}: {row}"
        );
        let sql = format!(
            "SELECT COVAR_POP(x,x)+1 AS p, 1<COVAR_SAMP(x,x) AS s, CORR(x,x)*2 AS c, ABS(COVAR_POP(x,x)) AS a, SIGN(CORR(x,x)) AS z FROM UNNEST([{ty} '9007199254740992',{ty} '9007199254740994']) x"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        assert_eq!(
            result.rows[0],
            json!({"p":2.0,"s":true,"c":2.0,"a":1.0,"z":1.0}),
            "{ty}"
        );
        let sql = format!(
            "SELECT COVAR_POP(x,x) p, COVAR_SAMP(x,x) s, CORR(x,x) c FROM UNNEST([{ty} '1']) x"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows[0], json!({"p":0.0,"s":null,"c":null}), "{ty}");
    }
}

#[test]
fn binary_statistics_keep_integer_and_float_inputs() {
    let e = Engine::open(None).unwrap();
    for query in [
        "SELECT COVAR_POP(x,y) p, COVAR_SAMP(x,y) s, CORR(x,y) c FROM UNNEST([STRUCT(1 AS x,2.0 AS y),STRUCT(3 AS x,4.0 AS y)])",
        "SELECT COVAR_POP(y,x) p, COVAR_SAMP(y,x) s, CORR(y,x) c FROM UNNEST([STRUCT(1 AS x,2.0 AS y),STRUCT(3 AS x,4.0 AS y)])",
        "SELECT COVAR_POP(x,y) p, COVAR_SAMP(x,y) s, CORR(x,y) c FROM UNNEST([STRUCT(1 AS x,2 AS y),STRUCT(3 AS x,4 AS y)])",
        "SELECT COVAR_POP(x,y) p, COVAR_SAMP(x,y) s, CORR(x,y) c FROM UNNEST([STRUCT(1 AS x,CAST(2 AS FLOAT64) AS y),STRUCT(3 AS x,CAST(4 AS FLOAT64) AS y)])",
        "SELECT COVAR_POP(y,x) p, COVAR_SAMP(y,x) s, CORR(y,x) c FROM UNNEST([STRUCT(1 AS x,CAST(2 AS FLOAT64) AS y),STRUCT(3 AS x,CAST(4 AS FLOAT64) AS y)])",
    ] {
        let result = e
            .query("p", query, &json!({}))
            .unwrap_or_else(|err| panic!("{query}: {err:?}"));
        assert_eq!(result.rows[0], json!({"p":1.0,"s":2.0,"c":1.0}), "{query}");
    }
}
