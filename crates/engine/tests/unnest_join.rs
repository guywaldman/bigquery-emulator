use bq_engine::Engine;
use serde_json::json;

#[test]
fn implicit_unnest_join_condition() {
    let e = Engine::open(None).unwrap();
    for (query, rows) in [
        (
            "SELECT a,b FROM UNNEST([1,2]) a JOIN UNNEST(['x','y']) b ORDER BY a,b",
            vec![
                json!({"a":1,"b":"x"}),
                json!({"a":1,"b":"y"}),
                json!({"a":2,"b":"x"}),
                json!({"a":2,"b":"y"}),
            ],
        ),
        (
            "SELECT a,b FROM UNNEST([1,2]) a LEFT JOIN UNNEST(ARRAY<INT64>[]) b ORDER BY a",
            vec![json!({"a":1,"b":null}), json!({"a":2,"b":null})],
        ),
        (
            "SELECT a,b FROM UNNEST([1,2]) a JOIN UNNEST([1,2]) b ON a=b ORDER BY a",
            vec![json!({"a":1,"b":1}), json!({"a":2,"b":2})],
        ),
        (
            "SELECT x,t.n AS n FROM UNNEST([STRUCT(1 AS n,[1,2] AS vals),STRUCT(2 AS n,ARRAY<INT64>[])]) t LEFT JOIN UNNEST(t.vals) x ORDER BY n,x",
            vec![
                json!({"n":1,"x":1}),
                json!({"n":1,"x":2}),
                json!({"n":2,"x":null}),
            ],
        ),
    ] {
        assert_eq!(
            e.query("p", query, &json!({}))
                .unwrap_or_else(|err| panic!("{query}: {err:?}"))
                .rows,
            rows,
            "{query}"
        );
    }
    for join in ["JOIN", "RIGHT JOIN", "FULL JOIN"] {
        let query = format!(
            "SELECT a,b FROM UNNEST([1,2]) a WITH OFFSET {join} UNNEST(['x','y']) b WITH OFFSET USING (offset) ORDER BY a"
        );
        let result = e
            .query("p", &query, &json!({}))
            .unwrap_or_else(|err| panic!("{query}: {err:?}"));
        assert_eq!(
            result.rows,
            vec![json!({"a":1,"b":"x"}), json!({"a":2,"b":"y"})],
            "{query}"
        );
    }
}

#[test]
fn implicit_correlated_unnest_in_array_subquery() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH source AS (SELECT 1 AS id, [3,1,2] AS vals UNION ALL SELECT 2, ARRAY<INT64>[]) SELECT t.id, ARRAY(SELECT x FROM t.vals x ORDER BY x LIMIT 2) AS v FROM source AS t ORDER BY t.id";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"id":1,"v":[1,2]}), json!({"id":2,"v":[]})]
    );
}

#[test]
fn implicit_unnest_rejects_scalar() {
    let e = Engine::open(None).unwrap();
    let scalar = "WITH source AS (SELECT STRUCT(1 AS field) AS v) SELECT ARRAY(SELECT x FROM t.v x) AS result FROM source t";
    assert!(e.query("p", scalar, &json!({})).is_err());
}
