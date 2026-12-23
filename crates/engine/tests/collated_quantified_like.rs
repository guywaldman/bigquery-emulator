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
    let arrays = engine.query("p", "SELECT COLLATE('AbC','und:ci') LIKE ANY UNNEST(['abc', NULL]) AS a, 'ABC' LIKE ALL UNNEST([COLLATE('a%', 'und:ci'), '%c']) AS b, COLLATE(NULL, 'und:ci') LIKE ANY UNNEST(CAST(NULL AS ARRAY<STRING>)) AS empty, COLLATE('abc','und:ci') NOT LIKE ALL UNNEST(['ABC', NULL]) AS f", &json!({})).unwrap();
    assert_eq!(
        arrays.rows,
        vec![json!({"a":true,"b":true,"empty":false,"f":false})]
    );
    let subquery = engine.query("p", "SELECT x, COLLATE(x,'und:ci') LIKE ANY (SELECT p FROM UNNEST(['VALUE%', 'other']) p) AS v FROM UNNEST(['Value1', 'none']) x ORDER BY x", &json!({})).unwrap();
    assert_eq!(
        subquery.rows,
        vec![
            json!({"x":"Value1","v":true}),
            json!({"x":"none","v":false})
        ]
    );
    let mixed = engine.query("p", "SELECT 'ABC' LIKE ANY UNNEST(ARRAY_CONCAT([COLLATE('xyz','und:ci')], ['a%'])) AS a, 'Value1' LIKE ANY (SELECT COLLATE(p,'und:ci') FROM UNNEST(['VALUE%']) p) AS b, 'defA\u{070f}bCdef' LIKE ANY UNNEST([COLLATE('%ABC%','und:ci')]) AS c", &json!({})).unwrap();
    assert_eq!(mixed.rows, vec![json!({"a":true,"b":true,"c":true})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT COLLATE('x','binary') LIKE ANY UNNEST([COLLATE('x','und:ci')])",
                &json!({})
            )
            .is_err()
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
