use bq_engine::Engine;
use serde_json::json;

#[test]
fn exact_numeric_statistics_in_windows() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT VAR_POP(x) OVER () AS p, VAR_SAMP(x) OVER () AS s, STDDEV_POP(x) OVER () AS d FROM UNNEST([NUMERIC '9007199254740992', NUMERIC '9007199254740994']) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"p":1.0,"s":2.0,"d":1.0}),
            json!({"p":1.0,"s":2.0,"d":1.0})
        ]
    );
}

#[test]
fn exact_statistics_follow_sliding_frames_and_nulls() {
    let e = Engine::open(None).unwrap();
    for typ in ["NUMERIC", "BIGNUMERIC"] {
        let q = format!(
            "SELECT i, VAR_POP(x) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS p, VAR_SAMP(x) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s FROM UNNEST([STRUCT(1 AS i, {typ} '9007199254740992' AS x), (2, {typ} '9007199254740994'), (3, NULL), (4, {typ} '9007199254740996')]) ORDER BY i"
        );
        assert_eq!(
            e.query("p", &q, &json!({})).unwrap().rows,
            vec![
                json!({"i":1,"p":0.0,"s":null}),
                json!({"i":2,"p":1.0,"s":2.0}),
                json!({"i":3,"p":0.0,"s":null}),
                json!({"i":4,"p":0.0,"s":null})
            ],
            "{typ}"
        );
    }
}

#[test]
fn float_window_statistics_preserve_nan_and_scale() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT i, IF(x IS NULL, FALSE, IS_NAN(VAR_POP(x) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW))) AS n FROM UNNEST([STRUCT(1 AS i, 1.0 AS x),(2,IEEE_DIVIDE(0,0)),(3,2.0),(4,3.0)]) ORDER BY i";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"i":1,"n":false}),
            json!({"i":2,"n":true}),
            json!({"i":3,"n":true}),
            json!({"i":4,"n":false})
        ]
    );
    let q = "SELECT STDDEV_SAMP(x) OVER () AS s FROM UNNEST([8.98845e307,1.79769e308]) x";
    let r = e.query("p", q, &json!({})).unwrap();
    assert!((r.rows[0]["s"].as_f64().unwrap() / 6.355_793_947_356_224e307 - 1.0).abs() < 1e-14);
}

#[test]
fn numeric_window_statistics_with_distinct_values() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT VAR_POP(DISTINCT x) OVER () AS p FROM UNNEST([NUMERIC '9007199254740992',NUMERIC '9007199254740992',NUMERIC '9007199254740994']) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"p":1.0}); 3]
    );
}

#[test]
fn window_statistics_handle_empty_frames_and_untyped_nulls() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT VAR_POP(NULL) OVER () AS a, VAR_SAMP(NULL) OVER () AS b, STDDEV_POP(NULL) OVER () AS c";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":null,"b":null,"c":null})]
    );
    let q = "SELECT VAR_POP(x) OVER (ORDER BY x ROWS BETWEEN 1 PRECEDING AND 1 PRECEDING) AS v FROM UNNEST([1.0,2.0]) x ORDER BY x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"v":null}), json!({"v":0.0})]
    );
}

#[test]
fn covariance_windows_treat_nonfinite_pairs_as_nan() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT i, IS_NAN(COVAR_POP(x,x) OVER (ORDER BY i RANGE BETWEEN CURRENT ROW AND CURRENT ROW)) AS n FROM UNNEST([STRUCT(1 AS i, IEEE_DIVIDE(1,0) AS x), (2, 1.0), (2, IEEE_DIVIDE(0,0)), (3, 3.0)]) ORDER BY i,x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"i":1,"n":true}),
            json!({"i":2,"n":true}),
            json!({"i":2,"n":true}),
            json!({"i":3,"n":false})
        ]
    );
}

#[test]
fn numeric_covariance_windows_use_exact_intermediates() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT COVAR_POP(x,x) OVER () AS p, COVAR_SAMP(x,x) OVER () AS s, CORR(x,x) OVER () AS c FROM UNNEST([NUMERIC '9007199254740992', NUMERIC '9007199254740994']) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"p":1.0,"s":2.0,"c":1.0}); 2]
    );
}

#[test]
fn window_covariance_mixed_numeric_types_and_null_pairs() {
    let e = Engine::open(None).unwrap();
    for typ in ["NUMERIC", "BIGNUMERIC"] {
        let q = format!(
            "SELECT COVAR_POP(x,y) OVER () AS p, COVAR_SAMP(x,y) OVER () AS s, CORR(x,y) OVER () AS c FROM UNNEST([STRUCT({typ} '9007199254740992' AS x,1 AS y),({typ} '9007199254740994',3),(NULL,7)])"
        );
        let rows = e
            .query("p", &q, &json!({}))
            .unwrap_or_else(|error| panic!("{typ}: {error}"))
            .rows;
        assert!(
            rows.iter().all(|r| r == &json!({"p":1.0,"s":2.0,"c":1.0})),
            "{rows:?}"
        );
    }
    let q = "SELECT COVAR_POP(x,y) OVER () AS p FROM UNNEST([STRUCT(1.0 AS x,2.0 AS y),(3.0,4.0),(IEEE_DIVIDE(1,0),NULL)])";
    assert!(
        e.query("p", q, &json!({}))
            .unwrap()
            .rows
            .iter()
            .all(|r| r == &json!({"p":1.0}))
    );
}

#[test]
fn window_covariance_handles_mixed_float_and_fixed_point() {
    let e = Engine::open(None).unwrap();
    for typ in ["NUMERIC", "BIGNUMERIC"] {
        for q in [
            format!(
                "SELECT COVAR_POP(x,y) OVER () AS p FROM UNNEST([STRUCT({typ} '1' AS x,2.0 AS y),({typ} '3',4.0)])"
            ),
            format!(
                "SELECT COVAR_POP(y,x) OVER () AS p FROM UNNEST([STRUCT({typ} '1' AS x,2.0 AS y),({typ} '3',4.0)])"
            ),
        ] {
            let rows = e
                .query("p", &q, &json!({}))
                .unwrap_or_else(|error| panic!("{q}: {error}"))
                .rows;
            assert!(
                rows.iter()
                    .all(|r| (r["p"].as_f64().unwrap() - 1.0).abs() < 1e-12),
                "{rows:?}"
            );
        }
    }
}

#[test]
fn numeric_covariance_preserves_negative_sign_and_zero_variance() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT COVAR_POP(x,y) OVER () AS p, CORR(x,y) OVER () AS c FROM UNNEST([STRUCT(BIGNUMERIC '9007199254740992' AS x, BIGNUMERIC '3' AS y),(BIGNUMERIC '9007199254740994',BIGNUMERIC '1')])";
    assert!(
        e.query("p", q, &json!({}))
            .unwrap()
            .rows
            .iter()
            .all(|r| (r["p"].as_f64().unwrap() + 1.0).abs() < 1e-14
                && (r["c"].as_f64().unwrap() + 1.0).abs() < 1e-14)
    );
    let q = "SELECT IS_NAN(CORR(x,y) OVER ()) AS c FROM UNNEST([STRUCT(NUMERIC '1' AS x,NUMERIC '1' AS y),(NUMERIC '1',NUMERIC '2')])";
    assert!(
        e.query("p", q, &json!({}))
            .unwrap()
            .rows
            .iter()
            .all(|r| r["c"] == json!(true))
    );
}

#[test]
fn window_covariance_ignores_null_pairs() {
    let e = Engine::open(None).unwrap();
    for q in [
        "SELECT COVAR_POP(x,y) OVER () AS p, CORR(x,y) OVER () AS c FROM (SELECT NULL AS x, 1.0 AS y)",
        "SELECT COVAR_POP(x,y) OVER () AS p, CORR(x,y) OVER () AS c FROM (SELECT CAST(NULL AS NUMERIC) AS x, NUMERIC '1' AS y)",
        "SELECT COVAR_POP(x,y) OVER () AS p, CORR(x,y) OVER () AS c FROM (SELECT 1.0 AS x, CAST(NULL AS BIGNUMERIC) AS y)",
    ] {
        assert_eq!(
            e.query("p", q, &json!({}))
                .unwrap_or_else(|err| panic!("{q}: {err}"))
                .rows,
            vec![json!({"p":null,"c":null})]
        );
    }
}

#[test]
fn float_covariance_avoids_intermediate_underflow_and_overflow() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT COVAR_POP(x,y) OVER () AS p FROM UNNEST([STRUCT(1e-300 AS x,1e300 AS y),(1.0000000000000027e-300,1.0000000000000024e300)])";
    let r = e.query("p", q, &json!({})).unwrap();
    let covariance = r.rows[0]["p"].as_f64().unwrap();
    assert!(
        covariance > 0.0 && (covariance / 1.5777218104420236e-30 - 1.0).abs() < 0.2,
        "{covariance}"
    );
    let q = "SELECT COVAR_POP(x,y) OVER () AS p FROM UNNEST([STRUCT(-1e308 AS x,-1e-308 AS y),(1e308,1e-308)])";
    let r = e.query("p", q, &json!({})).unwrap();
    assert!((r.rows[0]["p"].as_f64().unwrap() - 1.0).abs() < 1e-14);
}
