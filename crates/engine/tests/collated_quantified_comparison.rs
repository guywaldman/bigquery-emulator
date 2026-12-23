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

#[test]
fn collation_in_quantified_subquery() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT COLLATE('A','und:ci') = ANY (SELECT 'a' UNION ALL SELECT 'b') AS a, 'A' = ANY (SELECT 'a' UNION ALL SELECT COLLATE('b','und:ci')) AS b, COLLATE('A','und:ci') != ALL (SELECT 'b' UNION ALL SELECT NULL) AS c, COLLATE('é','und:ci') = ANY (SELECT 'é') AS d";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":true,"c":null,"d":true})]
    );
    let q = "SELECT COLLATE('a','binary') = ANY (SELECT COLLATE('a','und:ci'))";
    assert!(e.query("p", q, &json!({})).is_err());
}

#[test]
fn collation_with_quantified_expression_values() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT COLLATE('tuesday','und:ci') = ANY (UPPER('tuesday')) AS a, UPPER('tuesday') = ANY (COLLATE('tuesday','und:ci')) AS b, COLLATE('tuesday','und:ci') = ANY UNNEST([UPPER('tuesday')]) AS c";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":true,"c":true})]
    );
}
