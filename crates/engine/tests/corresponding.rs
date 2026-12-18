use bq_engine::Engine;
use serde_json::json;

#[test]
fn full_union_corresponding_by_name() {
    let engine = Engine::open(None).unwrap();
    for modifier in ["FULL UNION ALL CORRESPONDING", "FULL UNION ALL BY NAME"] {
        let sql = format!("SELECT 1 AS a {modifier} SELECT 2 AS b");
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(
            result.rows,
            vec![json!({"a":1,"b":null}), json!({"a":null,"b":2})],
            "{sql}"
        );
    }
    let sql = "SELECT 1 AS a FULL UNION DISTINCT CORRESPONDING SELECT 1 AS a";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":1})]);
}

#[test]
fn full_union_corresponding_explicit_columns() {
    let engine = Engine::open(None).unwrap();
    let sql =
        "SELECT 1 AS a, 2 AS unused FULL UNION ALL CORRESPONDING BY (b, a) SELECT 3 AS b, 4 AS a";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["name"], "b");
    assert_eq!(
        result.rows,
        vec![json!({"b":null,"a":1}), json!({"b":3,"a":4})]
    );
    let sql = "SELECT 1 AS a FULL UNION ALL BY NAME ON (b, a) SELECT 3 AS b, 4 AS a";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"b":null,"a":1}), json!({"b":3,"a":4})]
    );
    let sql = "SELECT 1 AS a, 2 AS hidden FULL UNION DISTINCT CORRESPONDING BY (a) SELECT 1 AS a, 3 AS hidden";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":1})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT 1 AS a FULL UNION ALL CORRESPONDING BY (missing) SELECT 2 AS a",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn corresponding_modes_and_nested_positional_sets() {
    let engine = Engine::open(None).unwrap();
    let cases = [
        (
            "SELECT 1 AS a, 2 AS b UNION ALL CORRESPONDING SELECT 3 AS b, 4 AS c",
            vec![json!({"b":2}), json!({"b":3})],
        ),
        (
            "SELECT 1 AS a, 2 AS b LEFT UNION ALL CORRESPONDING SELECT 3 AS b, 4 AS c",
            vec![json!({"a":1,"b":2}), json!({"a":null,"b":3})],
        ),
        (
            "SELECT 1 AS a, 2 AS b INTERSECT DISTINCT CORRESPONDING SELECT 2 AS b, 4 AS a",
            Vec::new(),
        ),
        (
            "(SELECT 1 AS a UNION ALL SELECT 2 AS a) FULL UNION ALL CORRESPONDING SELECT 3 AS b",
            vec![
                json!({"a":1,"b":null}),
                json!({"a":2,"b":null}),
                json!({"a":null,"b":3}),
            ],
        ),
    ];
    for (sql, expected) in cases {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(result.rows, expected, "{sql}");
    }
    assert!(
        engine
            .query(
                "p",
                "SELECT 1 AS a UNION ALL BY NAME SELECT 2 AS b",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn strict_by_name_does_not_use_permissive_full_union() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT * FROM (SELECT 1 AS a) UNION ALL BY /* comment */ NAME SELECT * FROM (SELECT 2 AS b)";
    assert!(engine.query("p", sql, &json!({})).is_err());
    let sql = "SELECT 1 AS a UNION ALL BY /* comment */ NAME SELECT 2 AS a";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":1}), json!({"a":2})]);
}

#[test]
fn implicit_aliases_in_nested_by_name() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT SUM(a) AS total FROM (SELECT 1 a, 10 b UNION ALL BY NAME SELECT 20 b, 2 a)";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["total"], 3);
    let sql = "SELECT * FROM (SELECT 1 AS a) UNION ALL BY NAME SELECT * FROM (SELECT 2 AS a)";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":1}), json!({"a":2})]);
}

#[test]
fn corresponding_with_cte_and_except() {
    let engine = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT CAST(NULL AS INT64) AS a UNION ALL SELECT NULL) SELECT a FROM t FULL EXCEPT ALL CORRESPONDING BY (b, a) SELECT NULL AS b";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":null,"b":null})]);
    let sql = "WITH t AS (SELECT 1 AS a, 1 AS b UNION ALL SELECT 1, 1) (SELECT a, b FROM t EXCEPT ALL SELECT 1 AS b, 1 AS a) FULL UNION ALL CORRESPONDING SELECT 1 AS c, 1 AS b";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":1,"b":1,"c":null}), json!({"a":null,"b":1,"c":1})]
    );
    let sql = "WITH t AS /* first */ (SELECT 1 AS a), u AS (SELECT 2 AS b) /* body */ SELECT a FROM t FULL UNION ALL CORRESPONDING SELECT b FROM u";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":1,"b":null}), json!({"a":null,"b":2})]
    );
}

#[test]
fn outer_by_name_modes() {
    let engine = Engine::open(None).unwrap();
    for (mode, expected) in [
        (
            "FULL OUTER",
            vec![json!({"k":1,"a":2,"b":null}), json!({"k":3,"a":null,"b":4})],
        ),
        (
            "LEFT OUTER",
            vec![json!({"k":1,"a":2}), json!({"k":3,"a":null})],
        ),
    ] {
        let sql = format!("SELECT 1 AS k, 2 AS a {mode} UNION ALL BY NAME SELECT 3 AS k, 4 AS b");
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows, expected);
        assert!(
            result.schema["fields"]
                .as_array()
                .unwrap()
                .iter()
                .all(|field| field["type"] == "INTEGER")
        );
    }
}
