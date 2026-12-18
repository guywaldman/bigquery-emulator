use bq_engine::Engine;
use serde_json::json;

#[test]
fn ordered_comparisons_preserve_numeric_precision() {
    let engine = Engine::open(None).unwrap();
    for sql in [
        "SELECT NUMERIC '9007199254740992' < NUMERIC '9007199254740993' AS v",
        "SELECT BIGNUMERIC '9007199254740992' < NUMERIC '9007199254740993' AS v",
        "SELECT 9007199254740992 < 9007199254740993 AS v",
        "SELECT CAST(2 AS FLOAT64) < CAST(3 AS FLOAT64) AS v",
    ] {
        assert_eq!(
            engine.query("p", sql, &json!({})).unwrap().rows[0]["v"],
            true,
            "{sql}"
        );
    }
    let sql = "SELECT CAST(9007199254740992 AS FLOAT64) < CAST(9007199254740993 AS FLOAT64) AS v";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows[0]["v"],
        false
    );
}
