use bq_engine::Engine;
use serde_json::json;

#[test]
fn map_errors_report_distinct_sanitized_reasons() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT MAP_FROM_ARRAY([('secret',1),('secret',2)])",
            "Duplicate map key",
        ),
        (
            "SELECT MAP_INSERT(MAP_FROM_ARRAY([('a',1)]), 'secret',2,'secret',3)",
            "Duplicate map key argument",
        ),
        (
            "SELECT MAP_INSERT(MAP_FROM_ARRAY([('secret',1)]), 'secret',2)",
            "Map key already exists",
        ),
        (
            "SELECT MAP_REPLACE(MAP_FROM_ARRAY([('a',1)]), 'secret',2)",
            "Map key does not exist",
        ),
        (
            "SELECT MAP_FROM_ARRAY([('a',1)])[KEY('secret')]",
            "Map key not found",
        ),
    ] {
        assert_eq!(
            e.query("p", sql, &json!({})).err().unwrap().to_string(),
            expected,
            "{sql}"
        );
    }
}
