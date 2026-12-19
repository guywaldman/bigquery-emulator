use serde_json::json;

#[test]
fn triple_quoted_literals_preserve_contents_and_prefixes() {
    let e = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT '''abc\\n''' AS v", json!("abc\n")),
        ("SELECT '''a'b\"\nnext''' AS v", json!("a'b\"\nnext")),
        ("SELECT \"\"\"a''b\nnext\"\"\" AS v", json!("a''b\nnext")),
        ("SELECT r'''a\\nb''' AS v", json!("a\\nb")),
        ("SELECT TO_HEX(b'''a\\xFF''') AS v", json!("61ff")),
        ("SELECT TO_HEX(rb'''a\\n''') AS v", json!("615c6e")),
        ("SELECT 'a''b' AS v -- ''' ignored", json!("a'b")),
        ("SELECT CONCAT('''a,b''', 'c') AS v", json!("a,bc")),
    ] {
        assert_eq!(
            e.query("p", sql, &json!({}))
                .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
                .rows,
            vec![json!({"v":expected})]
        );
    }
    assert!(e.query("p", "SELECT '''unterminated", &json!({})).is_err());
}
