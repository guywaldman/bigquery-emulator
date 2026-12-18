use bq_engine::Engine;
use serde_json::json;

#[test]
fn basic_pipe_stages() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "FROM UNNEST([3, 1, 2]) AS x |> WHERE x > 1 |> EXTEND x * 10 AS y |> ORDER BY x |> LIMIT 1", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"x":2,"y":20})]);
    let result = engine
        .query("p", "SELECT '|>' AS x |> SELECT x", &json!({}))
        .unwrap();
    assert_eq!(result.rows, vec![json!({"x":"|>"})]);
    let result = engine
        .query(
            "p",
            "FROM UNNEST([1, 1, 2]) AS x |> DISTINCT |> ORDER BY x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"x":1}), json!({"x":2})]);
    let result = engine
        .query("p", "SELECT 1 AS x |> SELECT x; -- end", &json!({}))
        .unwrap();
    assert_eq!(result.rows, vec![json!({"x":1})]);
    let result = engine
        .query(
            "p",
            "SELECT 1 AS x -- source\n |> SELECT x -- stage",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"x":1})]);
    let long_query = format!("SELECT 1 AS x {}", "|> SELECT x ".repeat(65));
    assert!(engine.query("p", &long_query, &json!({})).is_err());
    let result = engine
        .query(
            "p",
            "SELECT 1 AS a, 2 AS b, 3 AS c |> DROP c |> RENAME a AS b, b AS a",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"a":2,"b":1})]);
}
