use bq_engine::Engine;
use serde_json::json;

#[test]
fn string_subscripts_are_literal_object_keys() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", r#"SELECT j[''] AS empty, j['a.b'] AS dotted, j['a/b'] AS slash, j['~'] AS tilde, j['$'] AS dollar, JSON '[7]'['0'] AS wrong_type, j[0] AS wrong_index FROM (SELECT JSON '{"":1,"a.b":2,"a/b":3,"~":4,"$":5}' j)"#, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"empty":"1","dotted":"2","slash":"3","tilde":"4","dollar":"5","wrong_type":null,"wrong_index":null})
        ]
    );
    let r = e
        .query(
            "p",
            "SELECT j FROM (SELECT JSON '{\"key\":1}' j) WHERE j[''] IS NOT NULL",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows.is_empty());
    let r = e.query("p", "SELECT attributes FROM (SELECT JSON '{\"key\": \"value\"}' as attributes) WHERE attributes[''] IS NOT NULL", &json!({})).unwrap();
    assert!(r.rows.is_empty());
    let r = e.query("p", "SELECT attributes FROM (SELECT JSON '{\"\": \"value\"}' as attributes) WHERE attributes[''] IS NOT NULL", &json!({})).unwrap();
    assert_eq!(r.rows.len(), 1);
}
