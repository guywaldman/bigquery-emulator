use bq_engine::Engine;
use serde_json::json;

#[test]
fn value_table_contexts() {
    let e = Engine::open(None).unwrap();
    let query = |sql: &str| {
        e.query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"))
    };
    assert_eq!(
        query("SELECT AS STRUCT 1 AS a, 2 AS b").rows,
        vec![json!({"a":1,"b":2})]
    );
    assert_eq!(
        query("SELECT * FROM (SELECT AS STRUCT 1 AS a, 2 AS b)").rows,
        vec![json!({"a":1,"b":2})]
    );
    assert_eq!(
        query("SELECT (SELECT AS STRUCT 1 AS a, 2 AS b) AS v").rows,
        vec![json!({"v":{"a":1,"b":2}})]
    );
    assert_eq!(
        query("SELECT ARRAY(SELECT AS STRUCT x AS a FROM UNNEST([1,2]) x ORDER BY x) AS v").rows,
        vec![json!({"v":[{"a":1},{"a":2}]})]
    );
    assert_eq!(
        query("SELECT * FROM (SELECT AS VALUE STRUCT(1 AS a,2 AS b) AS ignored)").rows,
        vec![json!({"a":1,"b":2})]
    );
    assert_eq!(
        query("SELECT (SELECT AS VALUE 5 AS ignored) AS v").rows,
        vec![json!({"v":5})]
    );
    assert_eq!(
        query("SELECT (SELECT AS STRUCT 1 AS a WHERE FALSE) AS v").rows,
        vec![json!({"v":null})]
    );
    assert_eq!(
        query("SELECT ARRAY(SELECT AS STRUCT 1 AS a WHERE FALSE) AS v").rows,
        vec![json!({"v":[]})]
    );
    assert!(e.query("p", "SELECT AS VALUE 1, 2", &json!({})).is_err());
    assert_eq!(
        query("SELECT (SELECT AS STRUCT t.a AS x, t.b AS y) AS v FROM (SELECT 3 AS a,4 AS b) t")
            .rows,
        vec![json!({"v":{"x":3,"y":4}})]
    );
    assert_eq!(
        query("SELECT (SELECT AS STRUCT * FROM (SELECT 3 AS a,4 AS b)) AS v").rows,
        vec![json!({"v":{"a":3,"b":4}})]
    );
    assert_eq!(query("SELECT x, EXISTS(SELECT 1 FROM UNNEST([10,20]) y WHERE EXISTS(SELECT 1 WHERE x = 2 AND y = 20)) AS v FROM UNNEST([1,2]) x ORDER BY x").rows, vec![json!({"x":1,"v":false}),json!({"x":2,"v":true})]);
    assert_eq!(query("SELECT 'bq_internal.\"eq\"(' AS s, x, EXISTS(SELECT 1 FROM UNNEST([10,20]) y WHERE EXISTS(SELECT 1 WHERE x = 2 AND y = 20)) AS v FROM UNNEST([1,2]) x ORDER BY x").rows, vec![json!({"s":"bq_internal.\"eq\"(","x":1,"v":false}),json!({"s":"bq_internal.\"eq\"(","x":2,"v":true})]);
    assert_eq!(query("SELECT x, EXISTS(SELECT 1 FROM UNNEST([10,20]) x WHERE EXISTS(SELECT 1 WHERE x = 20)) AS v FROM UNNEST([1,2]) x ORDER BY x").rows, vec![json!({"x":1,"v":true}),json!({"x":2,"v":true})]);
}

#[test]
fn unnest_struct_parameter_fields_are_visible() {
    let e = Engine::open(None).unwrap();
    let config = json!({"parameterMode":"NAMED","queryParameters":[{"name":"params","parameterType":{"type":"ARRAY","arrayType":{"type":"STRUCT","structTypes":[{"name":"k","type":{"type":"STRING"}},{"name":"v","type":{"type":"INT64"}}]}},"parameterValue":{"arrayValues":[{"structValues":{"k":{"value":"price"},"v":{"value":"42"}}},{"structValues":{"k":{"value":"count"},"v":{"value":"7"}}}]}}]});
    let sql = "WITH t AS (SELECT @params AS params) SELECT (SELECT v FROM UNNEST(params) WHERE k='price') AS u, (SELECT p.v FROM UNNEST(params) AS p WHERE p.k='price') AS q FROM t";
    let result = e.query("p", sql, &config).unwrap();
    assert_eq!(result.rows, vec![json!({"u":42,"q":42})]);
    assert!(
        result.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["type"] == "INTEGER")
    );
    let sql = "SELECT (SELECT v FROM UNNEST(@params) WHERE k='price') AS u, (SELECT p.v FROM UNNEST(@params) AS p WHERE p.k='price') AS q";
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"u":42,"q":42})]
    );
    let sql = "WITH t AS (SELECT @params AS params, 'count' AS k, 99 AS v) SELECT (SELECT v FROM UNNEST(params) WHERE k='price') AS u FROM t";
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"u":42})]
    );
    let sql = "WITH t AS (SELECT @params AS params) SELECT (SELECT v FROM UNNEST(params), UNNEST(params) WHERE k='price') AS u FROM t";
    assert!(e.query("p", sql, &config).is_err());
}

#[test]
fn lateral_arrays_and_two_outer_scopes() {
    let e = Engine::open(None).unwrap();
    assert_eq!(
        e.query("p", "SELECT x FROM UNNEST(ARRAY(SELECT 1)) x", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"x":1})]
    );
    assert_eq!(
        e.query(
            "p",
            "WITH t AS (SELECT 1 AS x) SELECT x FROM t WHERE EXISTS(SELECT 1) AND x IN (SELECT 1)",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"x":1})]
    );
    let cases = [
        (
            "SELECT x, y FROM UNNEST([1,2,3]) AS x, UNNEST(ARRAY(SELECT z FROM UNNEST([x,x+10]) AS z WHERE x < 3 ORDER BY z)) AS y ORDER BY x,y",
            vec![
                json!({"x":1,"y":1}),
                json!({"x":1,"y":11}),
                json!({"x":2,"y":2}),
                json!({"x":2,"y":12}),
            ],
        ),
        (
            "SELECT x, y.a AS a FROM UNNEST([1,2]) AS x, UNNEST(ARRAY(SELECT AS STRUCT x AS a)) AS y ORDER BY x",
            vec![json!({"x":1,"a":1}), json!({"x":2,"a":2})],
        ),
        (
            "SELECT x, (SELECT (SELECT x + y) FROM UNNEST([10]) AS y) AS v FROM UNNEST([1,2]) AS x ORDER BY x",
            vec![json!({"x":1,"v":11}), json!({"x":2,"v":12})],
        ),
    ];
    assert_eq!(e.query("p", "SELECT (SELECT (SELECT x) FROM UNNEST([10]) AS x) AS v FROM UNNEST([1,2]) AS x ORDER BY x", &json!({})).unwrap().rows, vec![json!({"v":10}),json!({"v":10})]);
    assert_eq!(
        e.query("p", "SELECT (SELECT 1 WHERE FALSE) AS v", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":null})]
    );
    for (q, rows) in cases {
        assert_eq!(
            e.query("p", q, &json!({}))
                .unwrap_or_else(|err| panic!("{q}: {err}"))
                .rows,
            rows
        );
    }
}

#[test]
fn correlated_query_keeps_persistent_database_usable() {
    let path = std::env::temp_dir().join(format!("bq-correlated-{}.duckdb", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let e = Engine::open(Some(&path)).unwrap();
        e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        e.insert("p", "d", "t", &[json!({"n":42})]).unwrap();
        let q = "SELECT x, y, (SELECT (SELECT x + z) FROM UNNEST([10]) z) AS v FROM UNNEST([1,2,3]) x, UNNEST(ARRAY(SELECT a FROM UNNEST([x,x+10]) a WHERE x<3 ORDER BY a)) y ORDER BY x,y";
        assert_eq!(e.query("p", q, &json!({})).unwrap().rows.len(), 4);
        assert_eq!(
            e.query("p", &format!("{q}; -- trailing comment"), &json!({}))
                .unwrap()
                .rows
                .len(),
            4
        );
        assert_eq!(
            e.query("p", "SELECT n FROM `p.d.t`", &json!({}))
                .unwrap()
                .rows,
            vec![json!({"n":42})]
        );
        let unsupported = "SELECT x, (SELECT (SELECT SUM(x)) FROM UNNEST([10]) z) AS v FROM UNNEST([1]) x, UNNEST(ARRAY(SELECT x)) y";
        assert!(e.query("p", unsupported, &json!({})).is_err());
        assert_eq!(
            e.query("p", "SELECT n FROM `p.d.t`", &json!({}))
                .unwrap()
                .rows,
            vec![json!({"n":42})]
        );
    }
    let e = Engine::open(Some(&path)).unwrap();
    assert_eq!(
        e.query("p", "SELECT n FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":42})]
    );
    drop(e);
    std::fs::remove_file(path).unwrap();
}
