use bq_engine::Engine;
use serde_json::json;

#[test]
fn json_cast_rejects_nonfinite_values_inside_composites() {
    let engine = Engine::open(None).unwrap();
    for sql in [
        "SELECT CAST(CAST('NaN' AS FLOAT64) AS JSON)",
        "SELECT CAST([1.0, CAST('inf' AS FLOAT64)] AS JSON)",
        "SELECT CAST(STRUCT(CAST('-inf' AS FLOAT64) AS x) AS JSON)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let quoted = engine
        .query("p", "SELECT CAST(JSON '\"NaN\"' AS JSON) AS v", &json!({}))
        .unwrap();
    assert_eq!(quoted.rows, vec![json!({"v":"\"NaN\""})]);
    let result = engine.query("p", "SELECT SAFE_CAST([1.0, CAST('inf' AS FLOAT64)] AS JSON) IS NULL AS safe, CAST([1.0, 2.0] AS JSON) AS finite", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"safe":true,"finite":"[1.0,2.0]"})]);
}

#[test]
fn json_cast_preserves_decimal_and_datetime_values() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT CAST(BIGNUMERIC '1.00000000000000000000000000000000000001' AS JSON) AS n, CAST(DATETIME '2024-01-02 03:04:05' AS JSON) AS d, CAST([DATETIME '2024-01-02 03:04:05'] AS JSON) AS a", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"n":"1.00000000000000000000000000000000000001","d":"\"2024-01-02T03:04:05\"","a":"[\"2024-01-02T03:04:05\"]"})
        ]
    );
}
