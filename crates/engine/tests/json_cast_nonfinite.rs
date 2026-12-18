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
