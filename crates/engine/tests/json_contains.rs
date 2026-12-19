use serde_json::json;
#[test]
fn contains_observes_json_structure_and_numeric_values() {
    let e = bq_engine::Engine::open(None).unwrap();
    let q = r#"SELECT JSON_CONTAINS(JSON '[1,[3,4]]',JSON '3') a,
 JSON_CONTAINS(JSON '[1,[3,4]]',JSON '[[4,3,3]]') b,
 JSON_CONTAINS(JSON '{"x":[1,2],"y":3}',JSON '{"x":[2]}') c,
 JSON_CONTAINS(JSON '1.0',JSON '1') d,
 JSON_CONTAINS(JSON '9007199254740993',JSON '9.007199254740992e15') e,
 JSON_CONTAINS(JSON '9223372036854775808',JSON '9.223372036854776e18') f,
 JSON_CONTAINS(JSON 'null', JSON 'null') g,
 JSON_CONTAINS(CAST(NULL AS JSON), JSON 'null') h"#;
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":false,"b":true,"c":true,"d":true,"e":false,"f":true,"g":true,"h":null})]
    );
    assert!(
        e.query("p", "SELECT JSON_CONTAINS('1',JSON '1')", &json!({}))
            .is_err()
    );
}
