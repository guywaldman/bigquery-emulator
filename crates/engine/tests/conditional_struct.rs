use bq_engine::Engine;
use serde_json::json;

#[test]
fn conditional_struct_column_branches_coerce_by_position() {
    let engine = Engine::open(None).unwrap();
    for expression in [
        "IF(FALSE, l, r)",
        "COALESCE(n, r)",
        "IFNULL(n, r)",
        "CASE WHEN FALSE THEN l ELSE r END",
        "COALESCE(NULL, n, r)",
    ] {
        let sql = format!(
            "WITH q AS (SELECT STRUCT(11 AS a, 111 AS b) l, CAST(NULL AS STRUCT<a FLOAT64, b INT64>) n, STRUCT(22.5 AS c, 222 AS d) r) SELECT {expression} AS v FROM q"
        );
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(
            result.rows,
            vec![json!({"v":{"a":22.5,"b":222}})],
            "{expression}"
        );
        assert_eq!(result.schema["fields"][0]["fields"][0]["name"], "a");
    }
}

#[test]
fn array_concat_struct_columns_coerce_by_position() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "WITH q AS (SELECT [STRUCT(11 AS a,111 AS b)] l, [STRUCT(22.5 AS c,222 AS d)] r) SELECT ARRAY_CONCAT(l,r) AS v FROM q", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"v":[{"a":11.0,"b":111},{"a":22.5,"b":222}]})]
    );
    let nulls = engine.query("p", "WITH q AS (SELECT CAST(NULL AS ARRAY<STRUCT<a FLOAT64,b INT64>>) l, [STRUCT(22.5 AS c,222 AS d)] r) SELECT ARRAY_CONCAT(l,r) AS v FROM q", &json!({})).unwrap();
    assert_eq!(nulls.rows, vec![json!({"v":null})]);
}

#[test]
fn case_struct_constructors_coerce_by_position() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT CASE WHEN FALSE THEN STRUCT(11 AS a, 111 AS b) ELSE STRUCT(22.5 AS c, 222 AS d) END AS v", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"v":{"a":22.5,"b":222}})]);
}

#[test]
fn conditional_structs_preserve_nulls_nested_names_and_short_circuit() {
    let engine = Engine::open(None).unwrap();
    let q = "WITH q AS (SELECT STRUCT(11 AS a, STRUCT(111 AS x) AS b) l, STRUCT(22 AS c, CAST(NULL AS STRUCT<y INT64>) AS d) r, CAST(NULL AS STRUCT<c INT64,d STRUCT<y INT64>>) n) SELECT IF(FALSE,l,r) v, IF(FALSE,l,n) z FROM q";
    let result = engine.query("p", q, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"v":{"a":22,"b":null},"z":null})]);
    assert_eq!(
        result.schema["fields"][0]["fields"][1]["fields"][0]["name"],
        "x"
    );
    let result = engine
        .query(
            "p",
            "WITH q AS (SELECT 1 a, 2 b) SELECT IF(TRUE,a,b) v, 'a' || 'b' s FROM q",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"v":1,"s":"ab"})]);
    let result = engine
        .query(
            "p",
            "SELECT CASE WHEN TRUE THEN STRUCT(1 AS a) ELSE STRUCT(ERROR('unselected') AS b) END v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["v"]["a"], 1);
}

#[test]
fn conditional_structs_bind_parameters_and_multiple_expressions() {
    let engine = Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"11"}},{"parameterType":{"type":"BOOL"},"parameterValue":{"value":"false"}}]});
    let result = engine.query("p", "WITH q AS (SELECT STRUCT(? AS a,111 AS b) l, STRUCT(22.5 AS c,222 AS d) r) SELECT IF(?,l,r) v, IF(FALSE,l,r) w FROM q", &config).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"v":{"a":22.5,"b":222},"w":{"a":22.5,"b":222}})]
    );
    let projections = (0..20)
        .map(|i| format!("IF(FALSE,l,r) AS v{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let query = format!(
        "WITH q AS (SELECT STRUCT(11 AS a,111 AS b) l, STRUCT(22.5 AS c,222 AS d) r) SELECT {projections} FROM q"
    );
    let result = engine.query("p", &query, &json!({})).unwrap();
    assert_eq!(result.rows[0]["v19"], json!({"a":22.5,"b":222}));
    let query = "WITH q AS (SELECT STRUCT(? AS a,111 AS b) l, STRUCT(22.5 AS c,222 AS d) r) SELECT v.a FROM (SELECT IF(?,l,r) v FROM q)";
    let result = engine.query("p", query, &config).unwrap();
    assert_eq!(result.rows, vec![json!({"a":22.5})]);
}

#[test]
fn nested_struct_contexts_preserve_values_and_types() {
    let engine = Engine::open(None).unwrap();
    let cases = [
        (
            "WITH q AS (SELECT STRUCT(11 AS a,111 AS b) l, STRUCT(22 AS c,222 AS d) r) SELECT v.a FROM (SELECT IF(FALSE,l,r) v FROM q)",
            json!({"a":22}),
        ),
        (
            "WITH q AS (SELECT STRUCT(11 AS a,111 AS b) l, STRUCT(22 AS c,222 AS d) r) SELECT STRUCT(IF(FALSE,l,r) AS v) s FROM q",
            json!({"s":{"v":{"a":22,"b":222}}}),
        ),
        (
            "SELECT ARRAY_CONCAT([STRUCT(11 AS a,111 AS b)],[STRUCT(22 AS c,222 AS d)]) v",
            json!({"v":[{"a":11,"b":111},{"a":22,"b":222}]}),
        ),
        (
            "SELECT IF(FALSE,[STRUCT(11 AS a,111 AS b)],[STRUCT(22.5 AS c,222 AS d)]) v",
            json!({"v":[{"a":22.5,"b":222}]}),
        ),
        (
            "SELECT COALESCE(CAST(NULL AS ARRAY<STRUCT<a INT64,b INT64>>), [STRUCT(22 AS c,222 AS d)]) v",
            json!({"v":[{"a":22,"b":222}]}),
        ),
        (
            "SELECT IF(FALSE,STRUCT(STRUCT(NUMERIC '1.5' AS x) AS a),STRUCT(STRUCT(2 AS y) AS b)) v",
            json!({"v":{"a":{"x":"2.000000000"}}}),
        ),
    ];
    for (sql, expected) in cases {
        let r = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(r.rows, vec![expected], "{sql}");
    }
}

#[test]
fn nested_null_branch_infers_later_positional_struct_names() {
    let engine = Engine::open(None).unwrap();
    let source = "WITH q AS (SELECT IF(FALSE,STRUCT(NULL AS nested),NULL) n, IF(FALSE,STRUCT(STRUCT(11 AS a,111 AS b) AS nested),NULL) l, STRUCT(STRUCT(22 AS c,222 AS d) AS nested) r)";
    for expression in [
        "COALESCE(n,l,r)",
        "CASE WHEN FALSE THEN n WHEN FALSE THEN l ELSE r END",
    ] {
        let query = format!("{source} SELECT {expression} v FROM q");
        let r = engine.query("p", &query, &json!({})).unwrap();
        assert_eq!(
            r.rows,
            vec![json!({"v":{"nested":{"a":22,"b":222}}})],
            "{expression}"
        );
        assert_eq!(
            r.schema["fields"][0]["fields"][0]["fields"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
}
