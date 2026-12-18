use bq_engine::Engine;
use serde_json::json;

#[test]
fn standard_deviation_avoids_variance_overflow() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT STDDEV_SAMP(x) AS s, STDDEV_POP(x) AS p, VAR_POP(x) AS v FROM UNNEST([1.0, 2.2e304, -2.2e304]) x";
    let result = engine.query("p", sql, &json!({})).unwrap();
    let row = &result.rows[0];
    assert!((row["s"].as_f64().unwrap() / 2.2e304 - 1.0).abs() < 1e-14);
    assert!((row["p"].as_f64().unwrap() / 1.7962924780409973e304 - 1.0).abs() < 1e-14);
    assert_eq!(result.schema["fields"][0]["type"], "FLOAT");
    let sql = "SELECT STDDEV_SAMP(x) AS s, STDDEV_POP(x) AS p FROM UNNEST([1.0, 2.0, 3.0]) x";
    let row = &engine.query("p", sql, &json!({})).unwrap().rows[0];
    assert_eq!(row["s"], 1.0);
    assert!((row["p"].as_f64().unwrap() - (2.0_f64 / 3.0).sqrt()).abs() < 1e-14);
    let sql = "SELECT STDDEV_POP(x) AS p FROM UNNEST([CAST(9007199254740992 AS FLOAT64), CAST(9007199254740994 AS FLOAT64)]) x";
    let row = &engine.query("p", sql, &json!({})).unwrap().rows[0];
    assert!((row["p"].as_f64().unwrap() - 1.0).abs() < 1e-14);
    let sql = "SELECT STDDEV_SAMP(x) AS s, IS_NAN(STDDEV_POP(x)) AS p FROM UNNEST([CAST('inf' AS FLOAT64)]) x";
    let row = &engine.query("p", sql, &json!({})).unwrap().rows[0];
    assert!(row["s"].is_null());
    assert_eq!(row["p"], true);
}
