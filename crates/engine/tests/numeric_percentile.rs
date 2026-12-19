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
