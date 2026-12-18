#![cfg(feature = "collation")]
use bq_engine::Engine;
use serde_json::json;

#[test]
fn quantified_like_propagates_explicit_collation() {
    let engine = Engine::open(None).unwrap();
    let query = "SELECT COLLATE('GooGle','und:ci') LIKE ANY ('goo%', 'xxx') AS a, 'GooGle' LIKE ALL (COLLATE('%oog%', 'und:ci'), '%LE') AS b, COLLATE('defA\u{070f}bCdef','und:ci') LIKE ANY ('%abc%', '%xyz%') AS c, COLLATE('abc','und:ci') LIKE ANY (NULL, 'xxx') AS n, COLLATE('abc','und:ci') NOT LIKE ALL ('ABC', NULL) AS f";
    let result = engine.query("p", query, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":true,"b":true,"c":true,"n":null,"f":false})]
    );
    let boundaries = engine.query("p", "SELECT COLLATE('abCd','und:ci') LIKE ANY ('AB%CD') AS a, COLLATE('xabcd','und:ci') LIKE ANY ('ab%cd') AS b, COLLATE('abcdy','und:ci') LIKE ANY ('ab%cd') AS c, COLLATE('Ab','binary') LIKE ANY ('a%') AS d, COLLATE('x','und:ci') LIKE ANY (COLLATE('%', \"und:ci\")) AS e", &json!({})).unwrap();
    assert_eq!(
        boundaries.rows,
        vec![json!({"a":true,"b":false,"c":false,"d":false,"e":true})]
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT COLLATE('x','invalid') LIKE ANY ('%')",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT COLLATE('a','und:ci') LIKE ANY ('_')",
                &json!({})
            )
            .is_err()
    );
}
