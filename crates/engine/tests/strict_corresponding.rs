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
