use bq_engine::Engine;
use serde_json::json;

#[test]
fn safe_array_cast_fails_as_a_whole_and_preserves_input_errors() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT SAFE_CAST(['100', 'abc'] AS ARRAY<INT64>) IS NULL AS bad, SAFE_CAST(['1.5'] AS ARRAY<INT64>) IS NULL AS fractional, SAFE_CAST(['1', NULL, '2'] AS ARRAY<INT64>)[OFFSET(2)] AS good, SAFE_CAST(CAST(NULL AS ARRAY<STRING>) AS ARRAY<INT64>) IS NULL AS null_input";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"bad":true,"fractional":true,"good":2,"null_input":true})]
    );
    let sql = "SELECT SAFE_CAST(['true', 'false'] AS ARRAY<BOOL>)[OFFSET(0)] AS b, SAFE_CAST(['yes'] AS ARRAY<BOOL>) IS NULL AS bad_b, SAFE_CAST(['1.5'] AS ARRAY<FLOAT64>)[OFFSET(0)] AS f, SAFE_CAST(['x'] AS ARRAY<FLOAT64>) IS NULL AS bad_f, SAFE_CAST([1, 2] AS ARRAY<STRING>)[OFFSET(1)] AS s";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"b":true,"bad_b":true,"f":1.5,"bad_f":true,"s":"2"})]
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT SAFE_CAST([ERROR('input error')] AS ARRAY<INT64>)",
                &json!({})
            )
            .is_err()
    );
}
