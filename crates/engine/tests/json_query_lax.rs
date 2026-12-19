use serde_json::json;
#[test]
fn json_query_lax_unwraps_arrays_and_preserves_json_types() {
    let e = bq_engine::Engine::open(None).unwrap();
    let q = r#"SELECT TO_JSON_STRING(JSON_QUERY(JSON '{"a":[{"b":1},[{"b":2}],[[{"b":3}]]]}', 'lax $.a.b')) AS a, TO_JSON_STRING(JSON_QUERY(JSON '{"a":[{"b":1},[{"b":2}],[[{"b":3}]]]}', 'recursive lax $.a.b')) AS b, TO_JSON_STRING(JSON_QUERY(JSON '1','lax $[0]')) AS c, TO_JSON_STRING(JSON_QUERY(JSON '1','lax $[1]')) AS d, JSON_TYPE(JSON_QUERY(JSON '{"a":null}', 'lax $.a')) AS t"#;
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":"[1]","b":"[1,2,3]","c":"[1]","d":"[]","t":"array"})]
    );
    let q = r#"SELECT JSON_QUERY('{"a":[{"b":1},{"b":2}]}','lax $.a.b') AS s, JSON_QUERY(JSON '{"a":1}', '$.a') AS strict_value, JSON_QUERY(JSON '{"a":1}', '$.missing') IS NULL AS missing"#;
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"s":"[1,2]","strict_value":"1","missing":true})]
    );
    assert_eq!(result.schema["fields"][0]["type"], "STRING");
    assert_eq!(result.schema["fields"][1]["type"], "JSON");
    for q in [
        "SELECT JSON_QUERY(JSON '1','recursive $')",
        "SELECT JSON_QUERY(JSON '1','lax lax $')",
        "SELECT JSON_QUERY(JSON '1','lax $.')",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}
