use bq_engine::Engine;
use serde_json::json;

#[test]
fn union_struct_fields_follow_position_and_first_branch_names() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT STRUCT(11 AS x, 22 AS y) AS s UNION ALL SELECT STRUCT(33 AS y, 44 AS x) AS s",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"s":{"x":11,"y":22}}), json!({"s":{"x":33,"y":44}})]
    );
    assert_eq!(r.schema["fields"][0]["fields"][0]["name"], "x");
}

#[test]
fn ctas_unifies_nested_structs_by_position() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` AS SELECT 1 AS id, STRUCT(10 AS n, STRUCT(11 AS x, 12 AS y) AS s) AS v UNION ALL SELECT 2, (20, CAST(NULL AS STRUCT<INT64, INT64>))", &json!({})).unwrap();
    let r = e
        .query("p", "SELECT v FROM `p.d.t` ORDER BY id", &json!({}))
        .unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"v":{"n":10,"s":{"x":11,"y":12}}}),
            json!({"v":{"n":20,"s":null}})
        ]
    );
    assert_eq!(
        r.schema["fields"][0]["fields"][1]["fields"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn union_structs_widen_types_and_support_parameters_and_arrays() {
    let e = Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"9"}}]});
    let r = e
        .query(
            "p",
            "SELECT [STRUCT(1 AS a, 2 AS b)] AS s UNION ALL SELECT [STRUCT(3.5 AS b, ? AS a)] AS s",
            &config,
        )
        .unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"s":[{"a":1.0,"b":2}]}),
            json!({"s":[{"a":3.5,"b":9}]})
        ]
    );
    assert_eq!(r.schema["fields"][0]["fields"][0]["type"], "FLOAT");
}

#[test]
fn union_struct_order_and_limit_are_applied_after_union() {
    let e = Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    let r = e.query("p", "SELECT 2 AS id, STRUCT(11 AS x, 22 AS y) AS s UNION ALL SELECT 1, STRUCT(33 AS y, 44 AS x) ORDER BY id LIMIT ?", &config).unwrap();
    assert_eq!(r.rows, vec![json!({"id":1,"s":{"x":33,"y":44}})]);
}

#[test]
fn union_struct_handles_cte_and_multiple_branches() {
    let e = Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"5"}}]});
    let r = e.query("p", "WITH t AS (SELECT ? AS n) SELECT STRUCT(n AS x, 2 AS y) AS s FROM t UNION ALL SELECT STRUCT(3 AS y, 4 AS x) UNION ALL SELECT STRUCT(6 AS b, 7 AS a)", &config).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"s":{"x":5,"y":2}}),
            json!({"s":{"x":3,"y":4}}),
            json!({"s":{"x":6,"y":7}})
        ]
    );
}

#[test]
fn union_struct_preserves_trailing_comments() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT STRUCT(1 AS x, 2 AS y) AS s -- left\nUNION ALL SELECT STRUCT(3 AS y, 4 AS x) -- right\nORDER BY 1; -- end", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"s":{"x":1,"y":2}}), json!({"s":{"x":3,"y":4}})]
    );
}
