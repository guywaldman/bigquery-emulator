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
