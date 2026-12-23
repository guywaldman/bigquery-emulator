use bq_engine::Engine;
use serde_json::json;

#[test]
fn escaped_backtick_in_string_and_bytes() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query("p", r"SELECT 'a\`b' AS s, B'a\`b' AS b", &json!({}))
        .unwrap();
    assert_eq!(r.rows, vec![json!({"s":"a`b", "b":"YWBi"})]);
}
