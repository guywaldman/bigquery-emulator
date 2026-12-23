use bq_engine::Engine;
use serde_json::json;

#[test]
fn sampling_supports_system_bernoulli_and_reservoir() {
    let engine = Engine::open(None).unwrap();
    for (method, expected) in [
        ("SYSTEM(0 PERCENT)", 0),
        ("SYSTEM(100 PERCENT)", 50),
        ("BERNOULLI(0 PERCENT)", 0),
        ("BERNOULLI(100 PERCENT)", 50),
        ("RESERVOIR(5 ROWS)", 5),
        ("RESERVOIR(1000 ROWS)", 50),
    ] {
        let sql = format!(
            "SELECT COUNT(*) AS n FROM (SELECT * FROM UNNEST(GENERATE_ARRAY(1, 50))) TABLESAMPLE {method}"
        );
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows, vec![json!({"n": expected})], "{method}");
        assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
    }
    for method in ["SYSTEM(101 PERCENT)", "BERNOULLI(-1 PERCENT)"] {
        let sql = format!("SELECT * FROM (SELECT 1) TABLESAMPLE {method}");
        assert!(engine.query("p", &sql, &json!({})).is_err(), "{method}");
    }
}
