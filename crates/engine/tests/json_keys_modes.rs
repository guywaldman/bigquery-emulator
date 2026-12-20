use bq_engine::Engine;
use serde_json::json;

#[test]
fn keys_modes_are_case_insensitive() {
    let e = Engine::open(None).unwrap();
    let q = r#"SELECT JSON_KEYS(JSON '[{"a":{"b":1}}]', 1, mode => 'Strict') AS s, JSON_KEYS(JSON '[{"a":{"b":1}}]', 1, mode => 'Lax') AS l, JSON_KEYS(JSON '[[{"a":{"b":1}}]]', 1, mode => 'lax Recursive') AS r"#;
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"s":[],"l":["a"],"r":["a"]})]
    );
    assert!(
        e.query(
            "p",
            "SELECT JSON_KEYS(JSON '{}', 0, mode => 'invalid')",
            &json!({})
        )
        .is_err()
    );
}
