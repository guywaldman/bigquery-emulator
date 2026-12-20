use bq_engine::Engine;
use serde_json::json;

#[test]
fn aggregate_and_case_preserve_nonfinite_values() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "WITH t AS (SELECT CAST('NaN' AS FLOAT64) AS v UNION ALL SELECT 1.0) SELECT IS_NAN(SUM(v)) AS v FROM t",
        "WITH t AS (SELECT CAST('inf' AS FLOAT64) AS v UNION ALL SELECT CAST('-inf' AS FLOAT64)) SELECT IS_NAN(SUM(v)) AS v FROM t",
        "WITH t AS (SELECT CASE WHEN x = 1 THEN CAST('NaN' AS FLOAT64) ELSE CAST(x AS FLOAT64) END AS v FROM UNNEST([1,2]) x) SELECT IS_NAN(SUM(v)) AS v FROM t",
        "WITH t AS (SELECT CASE WHEN TRUE THEN CAST('NaN' AS FLOAT64) ELSE 1.0 END AS v) SELECT IS_NAN(v) AS v FROM t",
    ] {
        let result = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
        assert_eq!(result.rows[0]["v"], true, "{sql}");
    }
    let sql =
        "SELECT SUM(v) AS v FROM (SELECT VAR_POP(x) OVER() AS v FROM UNNEST([1.0,2.0,3.0]) x)";
    assert_eq!(e.query("p", sql, &json!({})).unwrap().rows[0]["v"], 2.0);
}

#[test]
fn default_and_ignore_percentile_order_nan_first() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH p AS (SELECT DISTINCT PERCENTILE_CONT(x, 0) OVER() AS c, PERCENTILE_DISC(x, 0 IGNORE NULLS) OVER() AS d FROM UNNEST([CAST(NULL AS FLOAT64), CAST('NaN' AS FLOAT64), CAST('-inf' AS FLOAT64), 1.0, CAST('inf' AS FLOAT64)]) x) SELECT IS_NAN(c) AS c, IS_NAN(d) AS d FROM p";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"c":true,"d":true})]
    );
    let sql = "WITH p AS (SELECT DISTINCT PERCENTILE_CONT(x, 0.25) OVER() AS a, PERCENTILE_CONT(x, 0.5) OVER() AS b, PERCENTILE_CONT(x, 0.75) OVER() AS c, PERCENTILE_DISC(x, 0.34) OVER() AS d FROM UNNEST([CAST('NaN' AS FLOAT64), 0.0, 2.0]) x) SELECT IS_NAN(a) AS a,b,c,d FROM p";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":0.0,"c":1.0,"d":0.0})]
    );
    let sql = "WITH t AS (SELECT 1 AS g, CAST('NaN' AS FLOAT64) AS x UNION ALL SELECT 1,2.0 UNION ALL SELECT 2,4.0 UNION ALL SELECT 2,6.0) SELECT DISTINCT g, IS_NAN(PERCENTILE_CONT(x, 0) OVER(PARTITION BY g)) AS n, PERCENTILE_DISC(x, 1) OVER(PARTITION BY g) AS hi FROM t ORDER BY g";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"g":1,"n":true,"hi":2.0}),
            json!({"g":2,"n":false,"hi":6.0})
        ]
    );
    let sql = "WITH p AS (SELECT DISTINCT PERCENTILE_CONT(x, 0) OVER() AS c, PERCENTILE_DISC(x, 1) OVER() AS d FROM UNNEST([CAST(NULL AS FLOAT64), CAST(NULL AS FLOAT64)]) x) SELECT c IS NULL AS c, d IS NULL AS d FROM p";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"c":true,"d":true})]
    );
    let sql = "WITH p AS (SELECT DISTINCT PERCENTILE_CONT(x, 1) OVER() AS c, PERCENTILE_DISC(x, 0) OVER() AS d FROM UNNEST([CAST('NaN' AS FLOAT64), CAST('NaN' AS FLOAT64)]) x) SELECT IS_NAN(c) AS c, IS_NAN(d) AS d FROM p";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"c":true,"d":true})]
    );
    let sql =
        "SELECT DISTINCT PERCENTILE_CONT(x, 0) OVER w AS c FROM UNNEST([1.0,2.0]) x WINDOW w AS ()";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"c":1.0})]
    );
    let sql = "WITH p AS (SELECT DISTINCT PERCENTILE_CONT(x, 0) OVER w AS c, PERCENTILE_DISC(x, 1) OVER w AS d FROM UNNEST([CAST(NULL AS FLOAT64), CAST(NULL AS FLOAT64)]) x WINDOW w AS ()) SELECT c IS NULL AS c, d IS NULL AS d FROM p";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"c":true,"d":true})]
    );
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, @p) OVER() AS c FROM UNNEST([CAST('NaN' AS FLOAT64), 0.0, 2.0]) x";
    let config = json!({"parameterMode":"NAMED","queryParameters":[{"name":"p","parameterType":{"type":"FLOAT64"},"parameterValue":{"value":"0.75"}}]});
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"c":1.0})]
    );
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, ?) OVER() AS c FROM UNNEST([CAST('NaN' AS FLOAT64), 0.0, 2.0]) x";
    let config = json!({"parameterMode":"POSITIONAL","queryParameters":[{"parameterType":{"type":"FLOAT64"},"parameterValue":{"value":"0.75"}}]});
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"c":1.0})]
    );
}

#[test]
fn percentile_preserves_integer_and_numeric_types() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, NUMERIC '0.5') OVER() AS c, PERCENTILE_DISC(x, NUMERIC '0.5') OVER() AS d FROM UNNEST([NUMERIC '9007199254740992.000000001', NUMERIC '9007199254740992.000000003']) x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(result.schema["fields"][1]["type"], "NUMERIC");
    assert_eq!(result.rows[0]["c"], "9007199254740992.000000002");
    assert_eq!(result.rows[0]["d"], "9007199254740992.000000001");
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, 0.5) OVER() AS c, PERCENTILE_DISC(x, 0.5) OVER() AS d FROM UNNEST([1,3]) x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "FLOAT");
    assert_eq!(result.schema["fields"][1]["type"], "INTEGER");
    assert_eq!(result.rows, vec![json!({"c":2.0,"d":1})]);
}

#[test]
fn percentile_infinity_interpolation() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH p AS (SELECT DISTINCT PERCENTILE_CONT(x, 0.25) OVER() AS lo, PERCENTILE_CONT(x, 0.75) OVER() AS hi FROM UNNEST([CAST('-inf' AS FLOAT64), 1.0, CAST('inf' AS FLOAT64)]) x) SELECT IS_INF(lo) AND SIGN(lo) = -1 AS lo, IS_INF(hi) AND SIGN(hi) = 1 AS hi FROM p";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"lo":true,"hi":true})]
    );
}

#[test]
fn covariance_nonfinite_and_complete_pairs() {
    let e = Engine::open(None).unwrap();
    for special in ["inf", "-inf", "nan"] {
        let sql = format!(
            "SELECT IS_NAN(COVAR_POP(y,x)) AS v FROM UNNEST([STRUCT(1.0 AS y,2.0 AS x),(3.0,CAST('{special}' AS FLOAT64))])"
        );
        assert_eq!(
            e.query("p", &sql, &json!({})).unwrap().rows,
            vec![json!({"v":true})],
            "{sql}"
        );
    }
    let sql = "SELECT COVAR_POP(y,x) AS v FROM UNNEST([STRUCT(1.0 AS y,2.0 AS x),(3.0,4.0),(CAST('inf' AS FLOAT64),NULL)])";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":1.0})]
    );
    let sql =
        "SELECT COVAR_POP(y,x) AS v FROM UNNEST([STRUCT(CAST(NULL AS FLOAT64) AS y,1.0 AS x)])";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":null})]
    );
}

#[test]
fn percentile_cont_empty_float_partitions_return_null() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT DISTINCT g, PERCENTILE_CONT(x, 0 IGNORE NULLS) OVER(PARTITION BY g) AS a, PERCENTILE_CONT(x, 0.375 IGNORE NULLS) OVER(PARTITION BY g) AS b, PERCENTILE_CONT(x, 0.5) OVER(PARTITION BY g) AS c, PERCENTILE_CONT(x, 1) OVER(PARTITION BY g) AS d FROM UNNEST([STRUCT(1 AS g, CAST(NULL AS FLOAT64) AS x), STRUCT(2 AS g, 2.0 AS x), STRUCT(2 AS g, 4.0 AS x)]) ORDER BY g";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"g":1,"a":null,"b":null,"c":null,"d":null}),
            json!({"g":2,"a":2.0,"b":2.75,"c":3.0,"d":4.0})
        ]
    );
    let fields = result.schema["fields"].as_array().unwrap();
    assert!(fields[1..].iter().all(|f| f["type"] == "FLOAT"));
}
