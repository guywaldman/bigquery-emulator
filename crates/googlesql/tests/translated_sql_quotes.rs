#[test]
fn escaped_json_keys_do_not_break_nested_query_scanning() {
    let sql = r###"SELECT (JSON '{"a\\"\\\\foo\\t@! \'bar": {"b.c": [10, 20]}}').`a\"\\foo\t@! \'bar`.`b.c`"###;
    let (translated, _) = googlesql::translate("p", None, sql).unwrap();
    assert!(translated.contains("b.c"));
    assert!(googlesql::translate("p", None, r###"SELECT (JSON '{"a.b":1}').`a.b`"###).is_ok());
    assert!(googlesql::translate("p", None, r###"SELECT STRUCT(1 AS `a\\b`).`a\\b`"###).is_ok());
    let nested = r###"SELECT (SELECT 'a\\' AS value), (SELECT 42)"###;
    assert!(googlesql::translate("p", None, nested).is_ok());
}
