use bq_engine::Engine;
use serde_json::json;

#[test]
fn legacy_json_extract_paths_support_bracket_keys() {
    let e = Engine::open(None).unwrap();
    let q = r#"SELECT JSON_EXTRACT(JSON '{"a":[1,{"b.c":[10,20]}]}', "$[a][1]['b.c']") AS a, JSON_EXTRACT_SCALAR(JSON '{"a.b":["x","y"]}', "$['a.b'][1]") AS b, JSON_EXTRACT_ARRAY(JSON '{"a.b":[1,2]}', "$['a.b']") AS c, JSON_EXTRACT_STRING_ARRAY(JSON '{"a.b":[1,"x"]}', "$['a.b']") AS d"#;
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":"[10,20]","b":"y","c":["1","2"],"d":["1","x"]})]
    );
    assert!(
        e.query(
            "p",
            r#"SELECT JSON_EXTRACT(JSON '{}', "$['unterminated]")"#,
            &json!({})
        )
        .is_err()
    );
    let q = r#"SELECT JSON_EXTRACT(JSON '{"a":1}', NULL) IS NULL AS a, JSON_EXTRACT_SCALAR(CAST(NULL AS JSON), "$['a']") IS NULL AS b"#;
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":true})]
    );
}

#[test]
fn legacy_path_parameter_is_bound() {
    let e = Engine::open(None).unwrap();
    let q = r#"SELECT JSON_EXTRACT_SCALAR(JSON '{"a.b":42}', @path) AS v"#;
    let config = json!({"queryParameters":[{"name":"path","parameterType":{"type":"STRING"},"parameterValue":{"value":"$['a.b']"}}]});
    assert_eq!(
        e.query("p", q, &config).unwrap().rows,
        vec![json!({"v":"42"})]
    );
    let q = r#"SELECT JSON_EXTRACT_SCALAR(JSON '{"a":1,"b":2}', p) AS v FROM UNNEST(['$[a]','$[b]']) p ORDER BY v"#;
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"v":"1"}), json!({"v":"2"})]
    );
}
