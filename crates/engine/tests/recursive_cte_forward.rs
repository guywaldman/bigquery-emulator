use bq_engine::Engine;
use serde_json::json;

#[test]
fn recursive_with_resolves_forward_dependencies() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "WITH RECURSIVE a AS (SELECT * FROM b), b AS (SELECT 42 AS x) SELECT x FROM a",
        "WITH RECURSIVE a AS (SELECT * FROM b), b AS (SELECT * FROM c), c AS (SELECT 42 AS x) SELECT x FROM a",
        "WITH RECURSIVE a AS (SELECT (SELECT x FROM b) AS x), b AS (SELECT 42 AS x) SELECT x FROM a",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows, vec![json!({"x":42})]);
        assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    }
    assert!(
        e.query(
            "p",
            "WITH a AS (SELECT * FROM b), b AS (SELECT 42 AS x) SELECT x FROM a",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "WITH RECURSIVE a AS (SELECT * FROM b), b AS (SELECT * FROM a) SELECT * FROM a",
            &json!({})
        )
        .is_err()
    );
    let r = e.query("p", "WITH RECURSIVE a AS (SELECT 1 AS x UNION ALL SELECT x+1 FROM a WHERE x < (SELECT limit_x FROM b)), b AS (SELECT 3 AS limit_x) SELECT x FROM a ORDER BY x", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"x":1}), json!({"x":2}), json!({"x":3})]);
    let config = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"40"}}]});
    let r = e
        .query(
            "p",
            "WITH RECURSIVE a AS (SELECT ?+x AS x FROM b), b AS (SELECT ? AS x) SELECT x FROM a",
            &config,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":42})]);
    let r = e.query("p", "WITH RECURSIVE a AS (SELECT ARRAY(SELECT x FROM b) AS x), b AS (SELECT 42 AS x) SELECT x FROM a", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"x":[42]})]);
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE p.d.b AS SELECT 10 AS x", &json!({}))
        .unwrap();
    let r = e
        .query(
            "p",
            "WITH RECURSIVE a AS (SELECT x FROM p.d.b), b AS (SELECT 42 AS x) SELECT x FROM a",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":10})]);
}
