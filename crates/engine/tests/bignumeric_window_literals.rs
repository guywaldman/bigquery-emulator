use bq_engine::Engine;
use serde_json::json;

#[test]
fn bignumeric_window_preserves_union_literal_precision() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT row_id, MIN(value) OVER (ORDER BY row_id) AS v FROM (SELECT 1 row_id, CAST(NULL AS BIGNUMERIC) value UNION ALL SELECT 2, 0 UNION ALL SELECT 3, 3.5 UNION ALL SELECT 4, -1.23000000000000000000000000000000000001) ORDER BY row_id", &json!({})).unwrap();
    assert_eq!(result.schema["fields"][1]["type"], "BIGNUMERIC");
    assert_eq!(
        result.rows[3]["v"]["__bq_bignumeric"],
        "-1.23000000000000000000000000000000000001"
    );
}

#[test]
fn explicit_float_union_stays_float() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT CAST(NULL AS BIGNUMERIC) AS v UNION ALL SELECT CAST(3.5 AS FLOAT64)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "FLOAT");
    assert_eq!(result.rows[1]["v"], 3.5);
}

#[test]
fn out_of_range_decimal_literal_is_rejected() {
    let engine = Engine::open(None).unwrap();
    assert!(engine.query("p", "SELECT CAST(NULL AS BIGNUMERIC) AS v UNION ALL SELECT 999999999999999999999999999999999999999999999999999.0", &json!({})).is_err());
}
