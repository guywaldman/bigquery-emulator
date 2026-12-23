use bq_engine::Engine;
use serde_json::json;

#[test]
fn comments_near_null_do_not_imply_arithmetic() {
    let engine = Engine::open(None).unwrap();
    for sql in [
        "SELECT IF(TRUE,NULL /* 1 */, 'a') AS x",
        "SELECT IF(TRUE,/* 1 */ NULL, 'a') AS x",
    ] {
        let r = engine.query("p", sql, &json!({})).unwrap();
        assert!(r.rows[0]["x"].is_null());
    }
    for sql in [
        "SELECT NULL /* comment */ + 1 AS x",
        "SELECT 1 + /* comment */ NULL AS x",
    ] {
        let r = engine.query("p", sql, &json!({})).unwrap();
        assert!(r.rows[0]["x"].is_null());
    }
}

#[test]
fn null_at_end_of_query() {
    let r = Engine::open(None)
        .unwrap()
        .query("p", "SELECT 1 AS x WHERE NULL IS NULL", &json!({}))
        .unwrap();
    assert_eq!(r.rows.len(), 1);
}
