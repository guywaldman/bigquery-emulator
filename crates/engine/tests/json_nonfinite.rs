use bq_engine::Engine;
use serde_json::json;

#[test]
fn to_json_quotes_nonfinite_numbers_in_nested_values() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT TO_JSON(CAST('NaN' AS FLOAT64)) AS n, TO_JSON([CAST('inf' AS FLOAT64),CAST('-inf' AS FLOAT64),1.5]) AS a, TO_JSON(STRUCT('Infinity' AS s, CAST('NaN' AS FLOAT64) AS n)) AS v, TO_JSON(-0.0) AS z, JSON_TYPE(TO_JSON(CAST(NULL AS INT64))) AS null_type";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"n":"\"NaN\"","a":"[\"Infinity\",\"-Infinity\",1.5]","v":"{\"s\":\"Infinity\",\"n\":\"NaN\"}","z":"-0.0","null_type":"null"})
        ]
    );
    let bytes = engine
        .query(
            "p",
            "SELECT TO_JSON(b'abc') AS v, TO_JSON(STRUCT(b'abc' AS b)) AS s, TO_JSON(FROM_BASE64('XHg0MQ==')) AS escaped",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        bytes.rows,
        vec![json!({"v":"\"YWJj\"", "s":"{\"b\":\"YWJj\"}", "escaped":"\"XHg0MQ==\""})]
    );
    assert_eq!(result.schema["fields"][0]["type"], "JSON");
}

#[cfg(feature = "geo")]
#[test]
fn json_geography_bytes_and_nonfinite_share_a_struct() {
    let engine = Engine::open(None).unwrap();
    let q = "SELECT TO_JSON(STRUCT(b'abc' AS b, ST_GEOGPOINT(1,2) AS g, CAST('NaN' AS FLOAT64) AS n, CAST(-0.0 AS FLOAT64) AS z)) AS v";
    let result = engine.query("p", q, &json!({})).unwrap();
    let value: serde_json::Value =
        serde_json::from_str(result.rows[0]["v"].as_str().unwrap()).unwrap();
    assert_eq!(
        value,
        json!({"b":"YWJj","g":"POINT(1 2)","n":"NaN","z":-0.0})
    );
}
