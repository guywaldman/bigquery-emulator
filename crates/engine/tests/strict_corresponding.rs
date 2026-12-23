use bq_engine::Engine;
use serde_json::json;
#[test]
fn strict_corresponding_after_quantifier() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT 1 AS a, 2 AS b UNION ALL STRICT CORRESPONDING SELECT 3 AS b, 4 AS a",
        "SELECT 1 AS a, 2 AS b UNION ALL STRICT CORRESPONDING BY (b,a) SELECT 3 AS b, 4 AS a",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows, vec![json!({"a":1,"b":2}), json!({"a":4,"b":3})]);
    }
}

#[test]
fn corresponding_ignores_unselected_duplicate_and_anonymous_columns() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT 1 AS a, 2 AS b, 2 AS b, 1 AS c UNION ALL CORRESPONDING BY (c,a) SELECT 2 AS b, 1 AS a, 2 AS b, 1 AS c",
        "SELECT 1 AS a, 9, 1 AS c UNION ALL CORRESPONDING BY (c,a) SELECT 8, 1 AS a, 1 AS c",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows, vec![json!({"a":1,"c":1}), json!({"a":1,"c":1})]);
    }
    assert!(
        e.query(
            "p",
            "SELECT 1 AS a,2 AS a UNION ALL CORRESPONDING BY (a) SELECT 1 AS a",
            &json!({})
        )
        .is_err()
    );
}
