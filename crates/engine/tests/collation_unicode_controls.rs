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
