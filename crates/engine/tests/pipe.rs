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

#[test]
fn pipe_with_preserves_input_and_cte_scope() {
    let engine = Engine::open(None).unwrap();
    engine
        .query("p", "CREATE TABLE kv AS SELECT 1 AS k", &json!({}))
        .unwrap();
    for (sql, expected) in [
        (
            "FROM kv |> WITH kv AS (SELECT 2 AS k) |> SELECT k AS old_k, (SELECT k FROM kv) AS new_k",
            vec![json!({"old_k":1,"new_k":2})],
        ),
        (
            "WITH kv AS (SELECT 1 AS k) SELECT (SELECT k FROM kv) AS old_k |> WITH kv AS (SELECT k+1 AS k FROM kv) |> CROSS JOIN kv",
            vec![json!({"old_k":1,"k":2})],
        ),
        (
            "SELECT NULL AS x |> WITH kv AS (SELECT 1 AS k UNION ALL SELECT 2), kv2 AS (FROM kv |> SET k=k+10) |> WITH kv3 AS (FROM kv2 |> SET k=k+100) |> WITH kv AS (FROM kv3 |> SET k=k+1000) |> CROSS JOIN kv |> ORDER BY k",
            vec![json!({"x":null,"k":1111}), json!({"x":null,"k":1112})],
        ),
        (
            "SELECT 1 AS a -- input comment\n |> WITH c AS (SELECT 2 AS b -- cte comment\n) -- stage comment\n |> CROSS JOIN c",
            vec![json!({"a":1,"b":2})],
        ),
        (
            "FROM (SELECT 1 AS a) |> AS t |> WITH unused AS (SELECT 2 AS b) |> SELECT t.a",
            vec![json!({"a":1})],
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows, expected, "{sql}");
    }
    assert!(
        engine
            .query(
                "p",
                "SELECT 1 |> WITH x AS (SELECT 1), x AS (SELECT 2)",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn pipe_analytic_filter_and_named_windows() {
    let engine = Engine::open(None).unwrap();
    let sql = "FROM (SELECT x FROM UNNEST([1,2,3]) x) |> WHERE RANK() OVER (ORDER BY x)=2";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"x":2})]
    );
    let sql = "FROM (SELECT x FROM UNNEST([1,2,3]) x) |> WHERE (RANK() OVER (ORDER BY x)=2)";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"x":2})]
    );
    let sql = "FROM (SELECT x FROM UNNEST([1,2,3]) x) |> WHERE (SELECT MAX(n) FROM (SELECT RANK() OVER (ORDER BY y) AS n FROM UNNEST([1,2]) y))=2 |> ORDER BY x";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"x":1}), json!({"x":2}), json!({"x":3})]
    );
    let sql = "FROM (SELECT x FROM UNNEST([1,2,3]) x) |> EXTEND SUM(x) OVER (w) AS running WINDOW w AS (ORDER BY x ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) # comment\n |> WHERE x > 1 |> ORDER BY x";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"x":2,"running":3}), json!({"x":3,"running":6})]
    );
}

#[test]
fn pipe_union_by_name_checks_columns() {
    let engine = Engine::open(None).unwrap();
    let sql = "FROM (SELECT 1 AS k, 'a' AS v) |> UNION ALL BY NAME (SELECT 'b' AS v, 2 AS k) |> ORDER BY k";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"k":1,"v":"a"}), json!({"k":2,"v":"b"})]
    );
    assert!(
        engine
            .query(
                "p",
                "FROM (SELECT 1 AS a) |> UNION ALL BY NAME (SELECT 2 AS b)",
                &json!({})
            )
            .is_err()
    );
}
