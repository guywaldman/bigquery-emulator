use bq_engine::Engine;
use serde_json::json;

#[test]
fn concat_formats_numeric_and_interval_values() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT CONCAT(NUMERIC '99999999999999999999999.87654321') AS a, CONCAT('a', NUMERIC '1.20', INTERVAL '1-1' YEAR TO MONTH) AS b, CONCAT(BIGNUMERIC '1.20') AS c, TO_HEX(CONCAT(b'a',b'\\x00')) AS d, CONCAT('a',NULL) AS n";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"a":"99999999999999999999999.87654321","b":"a1.21-1 0 0:0:0","c":"1.2","d":"6100","n":null})
        ]
    );
}

#[test]
fn concat_preserves_float_and_integer_formatting() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT CONCAT(1.23456789,-8765432.1,1e55) AS a, CONCAT(1234567890123456789) AS b",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":"1.23456789-8765432.11e+55","b":"1234567890123456789"})]
    );
}

#[test]
fn concat_uses_query_time_zone_and_keeps_argument_types() {
    let e = Engine::open(None).unwrap();
    let config =
        json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let q = "SELECT CONCAT(TIMESTAMP '2000-01-02 03:04:05.678') AS a, CONCAT('x', TIMESTAMP '2000-01-02 03:04:05.678') AS b, TO_HEX(CONCAT(b'a', b'\\x00')) AS c, CONCAT(NUMERIC '1.20') AS d, CONCAT(BIGNUMERIC '1.20') AS e, CONCAT(INTERVAL '1-1' YEAR TO MONTH) AS f";
    assert_eq!(
        e.query("p", q, &config).unwrap().rows,
        vec![
            json!({"a":"2000-01-02 03:04:05.678-08","b":"x2000-01-02 03:04:05.678-08","c":"6100","d":"1.2","e":"1.2","f":"1-1 0 0:0:0"})
        ]
    );
}

#[test]
fn concat_with_time_zone_keeps_parameter_binding() {
    let e = Engine::open(None).unwrap();
    let config = json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}], "queryParameters":[{"name":"v","parameterType":{"type":"STRING"},"parameterValue":{"value":"a"}}]});
    let q = "SELECT CONCAT(@v, @v) AS v";
    assert_eq!(
        e.query("p", q, &config).unwrap().rows,
        vec![json!({"v":"aa"})]
    );
}

#[test]
fn safe_concat_with_timezone_and_argument_errors() {
    let e = bq_engine::Engine::open(None).unwrap();
    let config = serde_json::json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    assert_eq!(
        e.query("p", "SELECT SAFE.CONCAT('a','b') AS v", &config)
            .unwrap()
            .rows,
        vec![serde_json::json!({"v":"ab"})]
    );
    assert!(
        e.query("p", "SELECT SAFE.CONCAT(CAST(1/0 AS STRING))", &config)
            .is_err()
    );
}
