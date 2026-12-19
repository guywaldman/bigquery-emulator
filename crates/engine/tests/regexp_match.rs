use bq_engine::Engine;
use serde_json::json;

#[test]
fn full_match_respects_alternatives_nulls_and_bytes() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", r"SELECT REGEXP_MATCH('abc', 'a|abc') AS full, REGEXP_MATCH('abc','a') AS partial, REGEXP_CONTAINS('abc','a') AS contains, REGEXP_MATCH(b'\xff\x00',b'\xff.') AS bytes, REGEXP_MATCH('abc',CAST(NULL AS STRING)) AS n", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"full":true,"partial":false,"contains":true,"bytes":true,"n":null})]
    );
}
