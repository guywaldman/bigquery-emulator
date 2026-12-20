use bq_engine::Engine;
use serde_json::json;

#[test]
fn numeric_percentile_preserves_precision_and_null_rules() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, NUMERIC '0.5') OVER() AS p FROM UNNEST([NUMERIC '9007199254740992', NUMERIC '9007199254740994']) x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(result.rows, vec![json!({"p":"9007199254740993.000000000"})]);
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, NUMERIC '0.5' RESPECT NULLS) OVER() AS p FROM UNNEST([CAST(NULL AS NUMERIC), NUMERIC '2', NUMERIC '4', NUMERIC '6']) x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"p":"3.000000000"})]);
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, 0.5) OVER() AS p FROM UNNEST([1.0, 2.0, 3.0]) x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "FLOAT");
    assert_eq!(result.rows, vec![json!({"p":2.0})]);
    for sql in [
        "SELECT PERCENTILE_CONT(x, NUMERIC '0.5') OVER() AS p FROM UNNEST([1.0, 3.0]) x LIMIT 1",
        "SELECT PERCENTILE_CONT(x, 0.5) OVER() AS p FROM UNNEST([NUMERIC '1', NUMERIC '3']) x LIMIT 1",
    ] {
        let result = e.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.schema["fields"][0]["type"], "FLOAT", "{sql}");
        assert_eq!(result.rows, vec![json!({"p":2.0})]);
    }
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, NUMERIC '0.5') OVER() AS p FROM UNNEST([NUMERIC '-0.000000001', NUMERIC '0']) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"p":"-0.000000001"})]
    );
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, 0.5) OVER() AS p FROM UNNEST([NUMERIC '0', NUMERIC '0.000000001']) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"p":0.0000000005})]
    );
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, NUMERIC '0.5') OVER() AS p FROM UNNEST([NUMERIC '-99999999999999999999999999999.999999999', NUMERIC '99999999999999999999999999999.999999999']) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"p":"0.000000000"})]
    );
    assert!(
        e.query(
            "p",
            "SELECT PERCENTILE_CONT(x, NUMERIC '1.1') OVER() FROM UNNEST([NUMERIC '1']) x",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn aggregate_percentile_respects_nulls_nan_and_exact_numeric() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT PERCENTILE_CONT(x, 0.5 RESPECT NULLS) AS c, PERCENTILE_DISC(x, 0.5 RESPECT NULLS) AS d, PERCENTILE_CONT(x, 0.5 IGNORE NULLS) AS i FROM UNNEST([CAST(NULL AS FLOAT64), 2.0, 4.0, 6.0]) x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"c":3.0,"d":2.0,"i":4.0})]);
    let sql = "SELECT IS_NAN(PERCENTILE_CONT(x, 0.0)) AS first_nan, PERCENTILE_CONT(x, 0.5) AS median FROM UNNEST([CAST('NaN' AS FLOAT64), 1.0, 3.0]) x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"first_nan":true,"median":1.0})]);
    let sql = "SELECT PERCENTILE_CONT(x, NUMERIC '0.5') AS p FROM UNNEST([NUMERIC '9007199254740992', NUMERIC '9007199254740994']) x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.rows, vec![json!({"p":"9007199254740993.000000000"})]);
}

#[test]
fn aggregate_bignumeric_percentile_preserves_exact_scale_and_type() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT PERCENTILE_CONT(x, BIGNUMERIC '0.5') AS p FROM UNNEST([BIGNUMERIC '9007199254740992.00000000000000000000000000000000000001', BIGNUMERIC '9007199254740992.00000000000000000000000000000000000003']) x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(
        r.rows[0]["p"]["__bq_bignumeric"],
        "9007199254740992.00000000000000000000000000000000000002"
    );
    for (values, expected) in [
        (
            "BIGNUMERIC '-0.00000000000000000000000000000000000001', BIGNUMERIC '0'",
            "-0.00000000000000000000000000000000000001",
        ),
        (
            "BIGNUMERIC '0.00000000000000000000000000000000000001', BIGNUMERIC '0'",
            "0.00000000000000000000000000000000000001",
        ),
        (
            "CAST(NULL AS BIGNUMERIC), BIGNUMERIC '-2', BIGNUMERIC '4', BIGNUMERIC '8'",
            "1",
        ),
    ] {
        let sql = format!(
            "SELECT PERCENTILE_CONT(x, BIGNUMERIC '0.5' RESPECT NULLS) AS p FROM UNNEST([{values}]) x"
        );
        let r = e.query("p", &sql, &json!({})).unwrap();
        assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
        assert_eq!(r.rows[0]["p"]["__bq_bignumeric"], expected, "{sql}");
    }
    let sql = "SELECT PERCENTILE_CONT(x, 0.5) AS p FROM UNNEST([BIGNUMERIC '1', BIGNUMERIC '3']) x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "FLOAT");
    assert_eq!(r.rows, vec![json!({"p":2.0})]);
    let sql = "SELECT PERCENTILE_CONT(x, BIGNUMERIC '1.1') FROM UNNEST([BIGNUMERIC '1']) x";
    assert!(e.query("p", sql, &json!({})).is_err());
    let sql = "SELECT PERCENTILE_CONT(x, BIGNUMERIC '0.5') AS p FROM UNNEST([CAST(NULL AS BIGNUMERIC)]) x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(r.rows[0]["p"], json!(null));
}
