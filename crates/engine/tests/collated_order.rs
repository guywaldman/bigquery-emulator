#![cfg(feature = "collation")]

use bq_engine::Engine;
use serde_json::json;

#[test]
fn collated_order_and_window_use_the_same_locale() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT x, RANK() OVER (ORDER BY x COLLATE 'en_US') AS r FROM UNNEST(['B','a','A','b']) AS x ORDER BY x COLLATE 'en_US'";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"x":"a","r":1}),
            json!({"x":"A","r":2}),
            json!({"x":"b","r":3}),
            json!({"x":"B","r":4})
        ]
    );
    let ordinal = engine.query("p", "SELECT s.x FROM UNNEST([STRUCT('B' AS x), STRUCT('a' AS x), STRUCT('A' AS x)]) s ORDER BY 1 COLLATE 'en_US'", &json!({})).unwrap();
    assert_eq!(
        ordinal.rows,
        vec![json!({"x":"a"}), json!({"x":"A"}), json!({"x":"B"})]
    );
    let binary = engine
        .query(
            "p",
            "SELECT x FROM UNNEST(['a','A']) x ORDER BY x COLLATE 'binary'",
            &json!({}),
        )
        .unwrap();
    assert_eq!(binary.rows, vec![json!({"x":"A"}), json!({"x":"a"})]);
    let insensitive = engine
        .query(
            "p",
            "SELECT COLLATE('A', 'en_US:ci') = 'a' AS same",
            &json!({}),
        )
        .unwrap();
    assert_eq!(insensitive.rows, vec![json!({"same": true})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT COLLATE('A', 'notalocale:ci') = 'a'",
                &json!({})
            )
            .is_err()
    );
    let regional = engine
        .query(
            "p",
            "SELECT COLLATE('A','en_CA:ci') = 'a' AS same",
            &json!({}),
        )
        .unwrap();
    assert_eq!(regional.rows, vec![json!({"same":true})]);
    assert!(
        engine
            .query("p", "SELECT COLLATE('A','en_XX:ci') = 'a'", &json!({}))
            .is_err()
    );
}

#[test]
fn collated_simple_case() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT CASE COLLATE('É','und:ci') WHEN 'é' THEN 1 ELSE 2 END AS a, CASE COLLATE('A','binary') WHEN 'a' THEN 1 ELSE 2 END AS b, CASE COLLATE(NULL,'und:ci') WHEN 'x' THEN 1 ELSE 2 END AS c, CASE 'A' WHEN COLLATE('x','und:ci') THEN 1 WHEN 'a' THEN 2 ELSE 3 END AS d", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":1,"b":2,"c":2,"d":2})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT CASE COLLATE('a','binary') WHEN COLLATE('a','und:ci') THEN 1 ELSE 0 END",
                &json!({})
            )
            .is_err()
    );
}
