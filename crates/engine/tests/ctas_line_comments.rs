use bq_engine::Engine;
use serde_json::json;
#[test]
fn ctas_union_preserves_line_comments() {
    let e = Engine::open(None).unwrap();
    e.query("p", "CREATE TABLE t AS SELECT 1 AS id, 'UTC' AS tz -- +00:00\n UNION ALL SELECT 2, 'Europe/Amsterdam' -- +01:00\n UNION ALL SELECT 3, NULL", &json!({})).unwrap();
    let r = e
        .query("p", "SELECT * FROM t ORDER BY id", &json!({}))
        .unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"id":1,"tz":"UTC"}),
            json!({"id":2,"tz":"Europe/Amsterdam"}),
            json!({"id":3,"tz":null})
        ]
    );
}
