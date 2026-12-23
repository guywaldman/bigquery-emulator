use bq_engine::Engine;
use serde_json::json;

#[test]
fn decimal_cast_reparses_direct_float_literals_without_changing_float_expressions() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT CAST(-123456789.123456789 AS NUMERIC) AS n, CAST(999.9999999999999999999 AS BIGNUMERIC) AS b, 0.1 + 0.2 = 0.3 AS same", &json!({})).unwrap();
    assert_eq!(r.rows[0]["n"], "-123456789.123456789");
    assert_eq!(r.rows[0]["b"]["__bq_bignumeric"], "999.9999999999999999999");
    assert_eq!(r.rows[0]["same"], false);
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.schema["fields"][1]["type"], "BIGNUMERIC");
    let r = e.query("p", "SELECT CAST(x AS NUMERIC) AS n, CAST(x AS BIGNUMERIC) AS b FROM (SELECT -123456789.123456789 AS x)", &json!({})).unwrap();
    assert_ne!(r.rows[0]["n"], "-123456789.123456789");
    assert_ne!(r.rows[0]["b"]["__bq_bignumeric"], "-123456789.123456789");
    let r = e
        .query(
            "p",
            "SELECT SAFE_CAST(1.0e100 AS NUMERIC) AS n, CAST(1.5e-3 AS NUMERIC) AS small",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["n"], json!(null));
    assert_eq!(r.rows[0]["small"], "0.001500000");
}

#[test]
fn union_boolean_column_preserves_decimal_window_precision() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT MIN(v) OVER () AS lo, MAX(v) OVER () AS hi FROM (SELECT TRUE AS flag, CAST(NULL AS NUMERIC) AS v UNION ALL SELECT FALSE, 3.5 UNION ALL SELECT TRUE, NUMERIC '-99999999999999999999999999999.999999999') ORDER BY flag LIMIT 1";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0]["lo"], "-99999999999999999999999999999.999999999");
    assert_eq!(r.rows[0]["hi"], "3.500000000");
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(
        e.query("p", "SELECT 0.1 + 0.2 = 0.3 AS same", &json!({}))
            .unwrap()
            .rows[0]["same"],
        false
    );
}
