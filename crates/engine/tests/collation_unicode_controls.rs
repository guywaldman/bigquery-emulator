#![cfg(feature = "collation")]
use bq_engine::Engine;
use serde_json::json;
#[test]
fn unicode_collation_comparison_grouping_and_distinct() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT COLLATE('ẞ','und:ci') = 'ß' AS case_eq, COLLATE('ẞ','und:ci') = 'ss' AS sharp_s, COLLATE('oran\u{2060}ge','und:ci') = 'orange' AS ignorable, COUNT(DISTINCT COLLATE(x,'und:ci')) AS n FROM UNNEST(['É','é','ẞ','ß','SS','oran\u{2060}ge','orange']) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"case_eq":true,"sharp_s":false,"ignorable":true,"n":4})]
    );
    let q = "SELECT COUNT(*) n FROM UNNEST(['É','é','ẞ','ß','SS','oran\u{2060}ge','orange']) x GROUP BY COLLATE(x,'und:ci') ORDER BY n";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"n":1}),
            json!({"n":2}),
            json!({"n":2}),
            json!({"n":2})
        ]
    );
}

#[test]
fn collated_distinct_aggregates() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ARRAY_LENGTH(ARRAY_AGG(DISTINCT COLLATE(x,'und:ci'))) AS a, ARRAY_LENGTH(SPLIT(STRING_AGG(DISTINCT COLLATE(x,'und:ci')), ',')) AS b, ARRAY_LENGTH(ARRAY_AGG(DISTINCT COLLATE(x,'binary'))) AS c FROM UNNEST(['É','é','A','a','b']) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":3,"b":3,"c":5})]
    );
    let q = "SELECT ARRAY_AGG(DISTINCT COLLATE(x,'und:ci')) AS a, STRING_AGG(DISTINCT COLLATE(x,'und:ci')) AS b FROM UNNEST([NULL,NULL]) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":[null],"b":null})]
    );
    let q = "SELECT ARRAY_AGG(DISTINCT COLLATE(x,'und:ci')) AS a, STRING_AGG(DISTINCT COLLATE(x,'und:ci')) AS b FROM UNNEST(CAST([] AS ARRAY<STRING>)) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":null,"b":null})]
    );
}

#[test]
fn collated_min_max_aggregate_and_window() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT MIN(COLLATE(x,'und:ci')) AS a, MAX(COLLATE(x,'und:ci')) AS b, MIN(COLLATE(x,'binary')) AS c, MAX(COLLATE(x,'binary')) AS d FROM UNNEST(['B','a','aBc','Hello',NULL]) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":"a","b":"Hello","c":"B","d":"aBc"})]
    );
    let q = "SELECT x, MIN(COLLATE(x,'und:ci')) OVER (ORDER BY n ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS m FROM UNNEST([STRUCT(1 AS n, 'b' AS x), (2, 'A'), (3, 'c')]) ORDER BY n";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"x":"b","m":"b"}),
            json!({"x":"A","m":"A"}),
            json!({"x":"c","m":"A"})
        ]
    );
    let named = "SELECT MIN(COLLATE(x,'und:ci')) OVER w AS m FROM UNNEST(['b','A']) x WINDOW w AS (PARTITION BY 1)";
    assert_eq!(
        e.query("p", named, &json!({})).unwrap().rows,
        vec![json!({"m":"A"}), json!({"m":"A"})]
    );
    let named = "SELECT MIN(COLLATE(x,'und:ci')) OVER `w` AS m FROM UNNEST(['b','A']) x WINDOW `w` AS (PARTITION BY 1)";
    assert_eq!(
        e.query("p", named, &json!({})).unwrap().rows,
        vec![json!({"m":"A"}), json!({"m":"A"})]
    );
    let q = "SELECT MIN(COLLATE(x,'und:ci')) AS a, MAX(COLLATE(x,'und:ci')) AS b FROM UNNEST(CAST([] AS ARRAY<STRING>)) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":null,"b":null})]
    );
}

#[test]
fn collated_window_partition_and_order() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT x, COUNT(*) OVER (PARTITION BY COLLATE(x,'und:ci')) AS n, DENSE_RANK() OVER (ORDER BY COLLATE(x,'und:ci')) AS r FROM UNNEST(['a','A','b']) x ORDER BY x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"x":"A","n":2,"r":1}),
            json!({"x":"a","n":2,"r":1}),
            json!({"x":"b","n":1,"r":2})
        ]
    );
    let q = "SELECT x, COUNT(*) OVER w AS n FROM UNNEST(['a','A','b']) x WINDOW w AS (PARTITION BY COLLATE(x,'binary')) ORDER BY x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"x":"A","n":1}),
            json!({"x":"a","n":1}),
            json!({"x":"b","n":1})
        ]
    );
}

#[test]
fn collated_min_max_grouped() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT 'B' AS x, 'one' AS g UNION ALL SELECT 'a','one' UNION ALL SELECT 'b','two') SELECT g, MIN(COLLATE(x,'und:ci')) AS a, MAX(COLLATE(x,'und:ci')) AS b FROM t GROUP BY g ORDER BY g";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"g":"one","a":"a","b":"B"}),
            json!({"g":"two","a":"b","b":"b"})
        ]
    );
}

#[test]
fn collation_ignorable_string_minimum() {
    let e = Engine::open(None).unwrap();
    let q = r"SELECT MIN(COLLATE(x,'und:ci')) AS a FROM UNNEST(['\x00']) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":"\u{0}"})]
    );
}

#[test]
fn invalid_collation_is_rejected_for_empty_aggregates() {
    let e = Engine::open(None).unwrap();
    for q in [
        "SELECT ARRAY_AGG(DISTINCT COLLATE(x,'notalocale:ci')) FROM UNNEST(CAST([] AS ARRAY<STRING>)) x",
        "SELECT MIN(COLLATE(x,'notalocale:ci')) FROM UNNEST(CAST([] AS ARRAY<STRING>)) x",
        "SELECT MIN(COLLATE(x,'notalocale:ci')) OVER () FROM UNNEST(CAST([] AS ARRAY<STRING>)) x",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}

#[test]
fn collated_like_uses_unicode_and_binary_semantics() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT COLLATE(NULL,'und:ci') LIKE 'abc' AS n, COLLATE('defAbCdef','und:ci') LIKE '%abc%' AS a, 'defA\\u070FbCdef' LIKE COLLATE('%abc%','und:ci') AS b, COLLATE('defAbCdef','binary') LIKE '%abc%' AS c, COLLATE('Ab','binary') LIKE 'A_' AS d, COLLATE('Ab','und:ci') NOT LIKE 'x%' AS e";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":null,"a":true,"b":true,"c":false,"d":true,"e":true})]
    );
    assert!(
        e.query(
            "p",
            "SELECT COLLATE('a','binary') LIKE COLLATE('a','und:ci')",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query("p", "SELECT COLLATE('a','und:ci') LIKE '_'", &json!({}))
            .is_err()
    );
}

#[test]
fn collated_membership_subquery() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT 'ab' AS x UNION ALL SELECT 'hel\\u06ddlo') SELECT 'Ab' IN (SELECT COLLATE(x,'und:ci') FROM t) AS a, COLLATE('hello','und:ci') IN (SELECT x FROM t) AS b, COLLATE('no','und:ci') NOT IN (SELECT x FROM t) AS c, COLLATE('x','und:ci') IN (SELECT CAST(NULL AS STRING)) AS n";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":true,"c":true,"n":null})]
    );
    assert!(
        e.query(
            "p",
            "SELECT COLLATE('a','binary') IN (SELECT COLLATE('a','und:ci'))",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn collated_membership_unnest() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT 'a' IN UNNEST([COLLATE('A','und:ci'),'b']) AS a, COLLATE('a','und:ci') IN UNNEST(['A','b']) AS b, 'a' IN UNNEST([COLLATE('A','binary'),'b']) AS c, COLLATE('x','und:ci') IN UNNEST(['a',NULL]) AS n";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":true,"b":true,"c":false,"n":null})]
    );
    assert!(
        e.query(
            "p",
            "SELECT COLLATE('a','binary') IN UNNEST([COLLATE('a','und:ci')])",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn collated_in_lists_propagates_and_validates_specification() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT 'A' IN (COLLATE('a','und:ci'),'b') AS a, 'z' IN (COLLATE('a','und:ci'),NULL) AS n, COLLATE('A','und:ci') NOT IN ('b','a') AS c, 'B' BETWEEN COLLATE('a','und:ci') AND 'c' AS d";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":true,"n":null,"c":false,"d":true})]
    );
    assert!(
        e.query(
            "p",
            "SELECT COLLATE('A','binary') IN (COLLATE('a','und:ci'))",
            &json!({})
        )
        .is_err()
    );
}
