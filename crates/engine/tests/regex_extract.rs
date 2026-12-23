use serde_json::json;

#[test]
fn regexp_extraction() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let cases = [
        ("REGEXP_EXTRACT('foobar', r'foo(.*)')", json!("bar")),
        ("REGEXP_SUBSTR('foobar', 'foo')", json!("foo")),
        ("REGEXP_EXTRACT('abc', 'z')", json!(null)),
        ("REGEXP_EXTRACT('abc', 'a*')", json!("a")),
        ("REGEXP_EXTRACT('abc', 'z*')", json!("")),
        ("REGEXP_EXTRACT_ALL('banana', 'ana')", json!(["ana"])),
        ("REGEXP_EXTRACT_ALL('a1b2', r'([0-9])')", json!(["1", "2"])),
        ("REGEXP_EXTRACT('a1b2c3', r'([0-9])', 3, 2)", json!("3")),
        ("REGEXP_EXTRACT('abc', '(?:a)(b)')", json!("b")),
        ("REGEXP_EXTRACT('a(b', r'a\\((b)')", json!("b")),
        ("REGEXP_EXTRACT('abc', 'b', 4)", json!(null)),
        ("REGEXP_EXTRACT(NULL, 'a')", json!(null)),
        ("REGEXP_EXTRACT('abc', NULL)", json!(null)),
    ];
    for (expression, expected) in cases {
        let sql = format!("SELECT {expression} AS value");
        let actual = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(actual.rows[0]["value"], expected, "{sql}");
    }
    for expression in [
        "REGEXP_EXTRACT('ab', '(a)(b)')",
        "REGEXP_EXTRACT_ALL('ab', '(a)(b)')",
        "REGEXP_EXTRACT('a', 'a', 0)",
        "REGEXP_EXTRACT('a', 'a', 1, 0)",
        "REGEXP_EXTRACT('a', '(')",
    ] {
        let sql = format!("SELECT {expression} AS value");
        assert!(engine.query("p", &sql, &json!({})).is_err(), "{sql}");
    }
    let result = engine.query("p", "WITH data AS (SELECT 'foo123' AS value, r'foo([0-9]+)' AS pattern UNION ALL SELECT 'bar', 'bar') SELECT REGEXP_EXTRACT(value, pattern) AS result FROM data", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"result":"123"}), json!({"result":"bar"})]
    );
}
