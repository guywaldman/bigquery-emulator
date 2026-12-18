#![cfg(feature = "collation")]
use bq_engine::Engine;
use serde_json::json;
#[test]
fn explicit_collation_applies_to_quantified_string_literals() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT COLLATE('A','und:ci') = ANY UNNEST(['a','b']) AS a, 'A' = ALL ('a', COLLATE('A','und:ci')) AS b, COLLATE('b','und:ci') > ALL ('A','B') AS c, COLLATE('É','und:ci') = ANY ('é','e') AS d, COLLATE('A','und:ci') = ANY (NULL,'b') AS n";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":true,"c":false,"d":true,"n":null})]
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT COLLATE('é','und:ci') = ANY ('e\u{301}') AS n",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"n":true})]
    );
    assert!(
        e.query(
            "p",
            "SELECT COLLATE('a','und:ci') = ANY (COLLATE('a','binary'))",
            &json!({})
        )
        .is_err()
    );
}
