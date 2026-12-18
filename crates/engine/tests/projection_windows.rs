use bq_engine::Engine;
use serde_json::{Value, json};

fn rows(engine: &Engine, sql: &str) -> Vec<Value> {
    engine
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .rows
}

#[test]
fn struct_casts_are_positional_and_recursive() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(STRUCT(42 AS a) AS STRUCT<b FLOAT64>) AS v, CAST(STRUCT(STRUCT(42 AS a) AS x) AS STRUCT<y STRUCT<b FLOAT64>>) AS n, (CAST(STRUCT(10 AS a,20 AS b) AS STRUCT<b INT64,a INT64>)).b AS p, TYPEOF(CAST(STRUCT(42 AS a) AS STRUCT<b FLOAT64>)) AS t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"v":{"b":42.0},"n":{"y":{"b":42.0}},"p":10,"t":"STRUCT<b FLOAT64>"})]
    );
    assert_eq!(result.schema["fields"][0]["fields"][0]["type"], "FLOAT");
    let sql = "WITH t AS (SELECT STRUCT(7 AS a) AS s UNION ALL SELECT CAST(NULL AS STRUCT<a INT64>)) SELECT CAST(s AS STRUCT<b FLOAT64>) AS v FROM t ORDER BY s.a NULLS FIRST";
    assert_eq!(
        rows(&e, sql),
        vec![json!({"v":null}), json!({"v":{"b":7.0}})]
    );
    assert!(
        e.query(
            "p",
            "SELECT CAST(STRUCT(1 AS a,2 AS b) AS STRUCT<c INT64>)",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT CAST(STRUCT(1 AS a) AS STRUCT<b INT64,c INT64>)",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT CAST(STRUCT('bad' AS a) AS STRUCT<b INT64>)",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn grouping_arithmetic_and_star_modifiers() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT GROUPING(a)*2+GROUPING(b) AS v FROM (SELECT 1 AS a,2 AS b) GROUP BY CUBE(a,b) ORDER BY v";
    assert_eq!(
        rows(&e, sql),
        vec![
            json!({"v":0}),
            json!({"v":1}),
            json!({"v":2}),
            json!({"v":3})
        ]
    );
    for prefix in ["", "WITH t AS (SELECT 1 AS a, 2 AS b) "] {
        let source = if prefix.is_empty() {
            "(SELECT 1 AS a, 2 AS b)"
        } else {
            "t"
        };
        let sql = format!(
            "{prefix}SELECT GROUPING(a)+GROUPING(b) AS v FROM {source} GROUP BY CUBE(a,b) ORDER BY v"
        );
        assert_eq!(
            rows(&e, &sql),
            vec![
                json!({"v":0}),
                json!({"v":1}),
                json!({"v":1}),
                json!({"v":2})
            ]
        );
    }
    for sql in [
        "SELECT * EXCEPT(b) REPLACE(a*10 AS a) FROM (SELECT 1 AS a,2 AS b,3 AS c)",
        "SELECT * FROM (SELECT * EXCEPT(b) REPLACE(a*10 AS a) FROM (SELECT 1 AS a,2 AS b,3 AS c))",
    ] {
        let result = e.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.rows, vec![json!({"a":10,"c":3})]);
        assert_eq!(
            result.schema["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["a", "c"]
        );
    }
    assert_eq!(
        rows(&e, "SELECT * EXCEPT(b) FROM (SELECT 1 AS a, 2 AS b)"),
        vec![json!({"a":1})]
    );
    assert_eq!(
        rows(
            &e,
            "SELECT * REPLACE(a*10 AS a) FROM (SELECT 1 AS a, 2 AS b)"
        ),
        vec![json!({"a":10,"b":2})]
    );
}

#[test]
fn window_partition_expressions_and_named_windows() {
    let e = Engine::open(None).unwrap();
    for window in [
        "w AS (PARTITION BY MOD(x,2) ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)",
        "w1 AS (PARTITION BY MOD(x,2)), w2 AS (w1 ORDER BY x), w AS (w2 ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)",
    ] {
        let sql = format!(
            "SELECT x,SUM(x) OVER w AS v FROM UNNEST([1,2,3,4]) x WINDOW {window} ORDER BY x"
        );
        assert_eq!(
            rows(&e, &sql),
            vec![
                json!({"x":1,"v":1}),
                json!({"x":2,"v":2}),
                json!({"x":3,"v":4}),
                json!({"x":4,"v":6})
            ]
        );
    }
    assert_eq!(
        rows(
            &e,
            "SELECT x, ROW_NUMBER() OVER (PARTITION BY ABS(x) ORDER BY x) AS v FROM UNNEST([-1,1,2]) x ORDER BY x"
        ),
        vec![
            json!({"x":-1,"v":1}),
            json!({"x":1,"v":2}),
            json!({"x":2,"v":1})
        ]
    );
    for expr in ["MOD(x,2)", "x%2"] {
        let sql = format!(
            "SELECT x,SUM(x) OVER (PARTITION BY {expr} ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS v FROM UNNEST([1,2,3,4]) x ORDER BY x"
        );
        assert_eq!(
            rows(&e, &sql),
            vec![
                json!({"x":1,"v":1}),
                json!({"x":2,"v":2}),
                json!({"x":3,"v":4}),
                json!({"x":4,"v":6})
            ]
        );
    }
    let sql = "SELECT x, ROW_NUMBER() OVER (PARTITION BY MOD(x,2) ORDER BY x) AS v FROM UNNEST([1,2,3,4]) x ORDER BY x";
    assert_eq!(
        rows(&e, sql),
        vec![
            json!({"x":1,"v":1}),
            json!({"x":2,"v":1}),
            json!({"x":3,"v":2}),
            json!({"x":4,"v":2})
        ]
    );
    let sql = "WITH t AS (SELECT x, MOD(x,2) AS k FROM UNNEST([1,2,3,4]) x) SELECT x, SUM(x) OVER w3 AS s, AVG(x) OVER w3 AS a, LAST_VALUE(x) OVER w3 AS l FROM t WINDOW w1 AS (PARTITION BY k), w2 AS (w1 ORDER BY x), w3 AS (w2 ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) ORDER BY x";
    assert_eq!(
        rows(&e, sql),
        vec![
            json!({"x":1,"s":1,"a":1.0,"l":1}),
            json!({"x":2,"s":2,"a":2.0,"l":2}),
            json!({"x":3,"s":4,"a":2.0,"l":3}),
            json!({"x":4,"s":6,"a":3.0,"l":4})
        ]
    );
    assert_eq!(
        rows(
            &e,
            "SELECT ABS(x) AS k, COUNT(*) AS n FROM UNNEST([-1,1,2]) x GROUP BY k ORDER BY k"
        ),
        vec![json!({"k":1,"n":2}), json!({"k":2,"n":1})]
    );
}
