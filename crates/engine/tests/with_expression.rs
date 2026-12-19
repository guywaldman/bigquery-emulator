use bq_engine::Engine;
use serde_json::json;

#[test]
fn with_expression_binds_sequentially_and_scopes_names() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT WITH(a AS 1, b AS a+2, a+b) x, WITH(a AS 'abc', b AS WITH(a AS 'def', CONCAT(a,'ghi')), CONCAT(a,b)) y", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"x":4,"y":"abcdefghi"})]);
    let r = e
        .query(
            "p",
            "SELECT WITH(x AS 2, x + t.x) v FROM (SELECT 5 x) t",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":7})]);
    assert!(
        e.query("p", "SELECT WITH(x AS 1, x AS 2, x)", &json!({}))
            .is_err()
    );
}

#[test]
fn with_expression_supports_aggregates() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT WITH(n AS COUNT(x), total AS SUM(x), total/n) v FROM UNNEST([1,4]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":2.5})]);
}

#[test]
fn qualified_aggregate() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT WITH(valuelen AS LENGTH(KeyValue.value), -- first comment
 keysum AS SUM(KeyValue.key), -- second comment
 valuelen + keysum) AS result -- third comment
 FROM (SELECT 1 AS key, 'abc' AS value UNION ALL SELECT 4 AS key, 'abc' AS value) KeyValue GROUP BY value", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"result":8})]);
}
