use bq_engine::Engine;
use serde_json::json;

#[test]
fn between_uses_ieee_comparisons_and_sql_null_logic() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT x, x BETWEEN 0 AND CAST('NaN' AS FLOAT64) a, x BETWEEN CAST('NaN' AS FLOAT64) AND NULL b, x NOT BETWEEN CAST('NaN' AS FLOAT64) AND NULL c FROM UNNEST([CAST(NULL AS FLOAT64), -1.0, 0.0, 1.0]) x ORDER BY x", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"x":null,"a":null,"b":null,"c":null}),
            json!({"x":-1.0,"a":false,"b":false,"c":true}),
            json!({"x":0.0,"a":false,"b":false,"c":true}),
            json!({"x":1.0,"a":false,"b":false,"c":true})
        ]
    );
    let r = e.query("p", "SELECT CAST('NaN' AS FLOAT64) NOT BETWEEN 1 AND NULL z, CAST('NaN' AS FLOAT64) BETWEEN NULL AND NULL a, CAST('NaN' AS FLOAT64) BETWEEN 1 AND NULL b, 5 BETWEEN 1 AND 10 c, 0 NOT BETWEEN 1 AND 10 d", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"z":true,"a":null,"b":false,"c":true,"d":true})]
    );
}

#[test]
fn temporal_between_keeps_implicit_literal_casts() {
    let e = Engine::open(None).unwrap();
    let config =
        json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let r = e.query("p", "SELECT CAST(NULL AS DATE) BETWEEN NULL AND NULL a, DATE '2024-01-01' BETWEEN '2023-01-01' AND '2025-01-01' b", &config).unwrap();
    assert_eq!(r.rows, vec![json!({"a":null,"b":true})]);
}
