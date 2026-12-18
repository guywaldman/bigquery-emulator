use bq_engine::Engine;
use serde_json::json;

#[test]
fn positional_struct_arrays_keep_values_and_types() {
    let engine = Engine::open(None).unwrap();
    let query = |sql: &str| {
        engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    };
    let result =
        query("SELECT [STRUCT(11 AS a,111 AS b),STRUCT(22,222),STRUCT(33 AS a,333 AS b)] AS v");
    assert_eq!(
        result.rows,
        vec![json!({"v":[{"a":11,"b":111},{"a":22,"b":222},{"a":33,"b":333}]})]
    );
    assert_eq!(
        result.schema["fields"][0]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["a", "b"]
    );
    assert_eq!(
        query("SELECT [STRUCT(11 AS a,111 AS b),STRUCT(22,222)][OFFSET(1)].a AS a").rows,
        vec![json!({"a":22})]
    );
    assert_eq!(
        query(
            "SELECT x.a,x.b FROM UNNEST([STRUCT(11 AS a,111 AS b),STRUCT(22,222)]) x ORDER BY x.a"
        )
        .rows,
        vec![json!({"a":11,"b":111}), json!({"a":22,"b":222})]
    );
    assert_eq!(
        query("SELECT ARRAY_AGG(x ORDER BY x.a) AS v FROM UNNEST([STRUCT(11 AS a),STRUCT(22)]) x")
            .rows,
        vec![json!({"v":[{"a":11},{"a":22}]})]
    );
    let result = query("SELECT [STRUCT(11 AS a,1.5 AS b),STRUCT(22.5,2)] AS v");
    assert_eq!(
        result.rows,
        vec![json!({"v":[{"a":11.0,"b":1.5},{"a":22.5,"b":2.0}]})]
    );
    assert_eq!(result.schema["fields"][0]["fields"][0]["type"], "FLOAT");
    let nested = engine.query("p", "SELECT CAST([STRUCT(STRUCT(11 AS a) AS x),STRUCT(STRUCT(22 AS a) AS x)] AS ARRAY<STRUCT<y STRUCT<b FLOAT64>>>) AS v", &json!({})).unwrap();
    assert_eq!(
        nested.rows,
        vec![json!({"v":[{"y":{"b":11.0}},{"y":{"b":22.0}}]})]
    );
    assert_eq!(
        nested.schema["fields"][0]["fields"][0]["fields"][0]["name"],
        "b"
    );
    assert_eq!(
        query("SELECT [STRUCT(STRUCT(11 AS x) AS n),STRUCT(STRUCT(22))] AS v").rows,
        vec![json!({"v":[{"n":{"x":11}},{"n":{"x":22}}]})]
    );
}

#[test]
fn arrays_of_structs_cast_positionally() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT CAST([STRUCT(11 AS a),STRUCT(22 AS a)] AS ARRAY<STRUCT<b FLOAT64>>) AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"v":[{"b":11.0},{"b":22.0}]})]);
    assert_eq!(result.schema["fields"][0]["fields"][0]["name"], "b");
    assert_eq!(result.schema["fields"][0]["fields"][0]["type"], "FLOAT");
    assert!(
        engine
            .query(
                "p",
                "SELECT CAST([STRUCT(1 AS a,2 AS b)] AS ARRAY<STRUCT<c INT64>>)",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn unnest_null_struct_array() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT e FROM UNNEST(CAST(NULL AS ARRAY<STRUCT<INT64>>)) e",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows.is_empty());
    assert_eq!(result.schema["fields"][0]["type"], "RECORD");
}

#[test]
fn explicitly_typed_struct_array_constructors() {
    let engine = Engine::open(None).unwrap();
    let query = |sql: &str| {
        engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"))
    };
    let result = query("SELECT ARRAY<STRUCT<a INT64>>[STRUCT(1),STRUCT(2)] AS v");
    assert_eq!(result.rows, vec![json!({"v":[{"a":1},{"a":2}]})]);
    assert_eq!(result.schema["fields"][0]["fields"][0]["name"], "a");
    let result = query("SELECT ARRAY<STRUCT<a INT64,b FLOAT64>>[STRUCT(1,2),STRUCT(3,4)] AS v");
    assert_eq!(
        result.rows,
        vec![json!({"v":[{"a":1,"b":2.0},{"a":3,"b":4.0}]})]
    );
    assert_eq!(
        query("SELECT STRUCT<a INT64,b FLOAT64>(1,2) AS v").rows,
        vec![json!({"v":{"a":1,"b":2.0}})]
    );
    let result = query(
        "SELECT ARRAY<STRUCT<x STRUCT<a INT64,b FLOAT64>>>[STRUCT(STRUCT(1,2)),STRUCT(STRUCT(3,4))] AS v",
    );
    assert_eq!(
        result.rows,
        vec![json!({"v":[{"x":{"a":1,"b":2.0}},{"x":{"a":3,"b":4.0}}]})]
    );
}
