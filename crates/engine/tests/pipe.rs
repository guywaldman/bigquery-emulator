use bq_engine::Engine;
use serde_json::json;

#[test]
fn recursive_pipe_union() {
    let engine = Engine::open(None).unwrap();
    for sql in [
        "SELECT 1 AS x |> RECURSIVE UNION ALL (FROM t |> SELECT x + 1 AS x |> WHERE x < 4) AS t |> ORDER BY x",
        "SELECT 1 AS x |> RECURSIVE UNION ALL (|> SELECT x + 1 AS x |> WHERE x < 4) |> ORDER BY x",
        "SELECT 1 AS x |> RECURSIVE UNION DISTINCT (SELECT x + 1 AS x FROM t WHERE x < 3) AS t |> ORDER BY x",
        "SELECT 1 AS x |> RECURSIVE UNION ALL (FROM t |> SELECT x + 1 AS x |> WHERE x < 4) AS t |> SELECT t.x |> ORDER BY x",
    ] {
        assert_eq!(
            engine.query("p", sql, &json!({})).unwrap().rows,
            vec![json!({"x":1}), json!({"x":2}), json!({"x":3})],
            "{sql}"
        );
    }
    let mut nested = "SELECT 1 AS x".to_string();
    for _ in 0..70 {
        nested = format!("SELECT 1 AS x |> RECURSIVE UNION ALL ({nested} |> SELECT x) AS t");
    }
    assert!(engine.query("p", &nested, &json!({})).is_err());
}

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

#[test]
fn pipe_set_operators_and_windows() {
    let engine = Engine::open(None).unwrap();
    for (sql, rows) in [
        (
            "SELECT 1 AS x |> UNION ALL (SELECT 2), (SELECT 3) |> WHERE x > 1 |> ORDER BY x",
            vec![json!({"x":2}), json!({"x":3})],
        ),
        (
            "FROM UNNEST([1, 1, 2]) x |> INTERSECT ALL (SELECT 1 UNION ALL SELECT 1) |> ORDER BY x",
            vec![json!({"x":1}), json!({"x":1})],
        ),
        (
            "FROM UNNEST([1, 1, 2]) x |> EXCEPT DISTINCT (SELECT 1)",
            vec![json!({"x":2})],
        ),
        (
            "FROM UNNEST([2, 1]) x |> WINDOW RANK() OVER (ORDER BY x) AS r |> ORDER BY x",
            vec![json!({"x":1,"r":1}), json!({"x":2,"r":2})],
        ),
    ] {
        assert_eq!(
            engine.query("p", sql, &json!({})).unwrap().rows,
            rows,
            "{sql}"
        );
    }
    let named = engine.query("p", "FROM UNNEST([2, 1]) x |> SELECT x, RANK() OVER w AS r WINDOW w AS (ORDER BY x) |> ORDER BY x", &json!({})).unwrap();
    assert_eq!(named.rows, vec![json!({"x":1,"r":1}), json!({"x":2,"r":2})]);
    assert!(
        engine
            .query("p", "SELECT 1 x |> UNION ALL ,, (SELECT 2)", &json!({}))
            .is_err()
    );
}

#[test]
fn pipe_if_only_runs_selected_branch() {
    let engine = Engine::open(None).unwrap();
    let sql = "FROM UNNEST([1, 2]) x |> IF false THEN ( |> SELECT ERROR('unselected') ) ELSEIF true THEN ( |> EXTEND x * 10 AS y |> IF false THEN ( |> SELECT missing ) ELSE ( |> WHERE x = 2 ) ) ELSE ( |> SELECT missing )";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"x":2,"y":20})]
    );
    assert_eq!(
        engine
            .query(
                "p",
                "SELECT 1 AS x |> IF false THEN ( |> SELECT missing )",
                &json!({})
            )
            .unwrap()
            .rows,
        vec![json!({"x":1})]
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT 1 AS x |> IF true THEN ( SELECT 2 )",
                &json!({})
            )
            .is_err()
    );
}
