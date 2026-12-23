use bq_engine::Engine;
use serde_json::json;

#[test]
fn literal_array_paths_follow_struct_types_and_nulls() {
    let engine = Engine::open(None).unwrap();
    let constructed = engine
        .query(
            "p",
            "SELECT [STRUCT([STRUCT(5 AS y, 6 AS z)] AS x), STRUCT([STRUCT(7, 8)])] AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        constructed.rows,
        vec![json!({"v":[{"x":[{"y":5,"z":6}]},{"x":[{"y":7,"z":8}]}]})]
    );
    let construction = "SELECT [STRUCT([STRUCT(5 AS y)] AS x), STRUCT(CAST(NULL AS ARRAY<STRUCT<y INT64>>)), STRUCT([STRUCT(6)])][OFFSET(2)].x[OFFSET(0)].y AS v";
    assert_eq!(
        engine.query("p", construction, &json!({})).unwrap().rows,
        vec![json!({"v":6})]
    );
    for (query, expected) in [
        (
            "SELECT v FROM UNNEST([STRUCT(1 AS x), STRUCT(2), NULL, STRUCT(NULL AS x)].x) v ORDER BY v",
            vec![
                json!({"v":null}),
                json!({"v":null}),
                json!({"v":1}),
                json!({"v":2}),
            ],
        ),
        (
            "SELECT v, o FROM UNNEST([STRUCT([STRUCT(2 AS y), STRUCT(1)] AS x), STRUCT([STRUCT(4 AS y)] AS x)].x.y) v WITH OFFSET o ORDER BY o",
            vec![
                json!({"v":2,"o":0}),
                json!({"v":1,"o":1}),
                json!({"v":4,"o":2}),
            ],
        ),
        (
            "SELECT FLATTEN([STRUCT([STRUCT(5 AS y)] AS x), STRUCT(CAST(NULL AS ARRAY<STRUCT<y INT64>>)), STRUCT([STRUCT(6)])].x.y) AS v",
            vec![json!({"v":[5,6]})],
        ),
    ] {
        let result = engine.query("p", query, &json!({})).unwrap();
        assert_eq!(result.rows, expected, "{query}");
    }
    for query in [
        "SELECT FLATTEN([1,2].x)",
        "SELECT v FROM UNNEST([STRUCT(1 AS x)].missing) v",
    ] {
        assert!(engine.query("p", query, &json!({})).is_err(), "{query}");
    }
    assert_eq!(
        engine
            .query("p", "SELECT STRUCT(7 AS x).x AS v", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":7})]
    );
    let siblings = engine
        .query(
            "p",
            "SELECT FLATTEN([STRUCT(1 AS x)].x) AS a, FLATTEN([STRUCT(2 AS y)].y) AS b",
            &json!({}),
        )
        .unwrap();
    assert_eq!(siblings.rows, vec![json!({"a":[1],"b":[2]})]);
    let ambiguous =
        "SELECT FLATTEN([STRUCT(STRUCT(1 AS a) AS x), STRUCT((SELECT STRUCT(2 AS b)) AS x)].x.a)";
    assert!(engine.query("p", ambiguous, &json!({})).is_err());
}

#[test]
fn paths_from_struct_expressions_and_typed_empty_arrays() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT v, o FROM UNNEST(STRUCT([STRUCT(2 AS y),STRUCT(1)] AS x).x.y) v WITH OFFSET o ORDER BY o",
            vec![json!({"v":2,"o":0}), json!({"v":1,"o":1})],
        ),
        (
            "SELECT FLATTEN(ARRAY<STRUCT<x INT64>>[].x) AS v",
            vec![json!({"v":[]})],
        ),
        (
            "SELECT FLATTEN(STRUCT([STRUCT([1,2] AS b),STRUCT([3] AS b)] AS a).a.b) AS v",
            vec![json!({"v":[1,2,3]})],
        ),
    ] {
        assert_eq!(
            engine.query("p", sql, &json!({})).unwrap().rows,
            expected,
            "{sql}"
        );
    }
    assert!(
        engine
            .query(
                "p",
                "SELECT FLATTEN(STRUCT([STRUCT(1 AS x)] AS a).a.missing)",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn correlated_array_paths_use_each_outer_row() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT id,v,o FROM (SELECT 1 AS id,[STRUCT(2 AS x),STRUCT(3 AS x)] AS a UNION ALL SELECT 2,[STRUCT(7 AS x)]) t CROSS JOIN UNNEST(t.a.x) v WITH OFFSET o ORDER BY id,o";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"v":2,"o":0}),
            json!({"id":1,"v":3,"o":1}),
            json!({"id":2,"v":7,"o":0})
        ]
    );
    let sql = "SELECT a,v FROM (SELECT 1 AS a, ARRAY<STRUCT<x INT64>>[] AS b) LEFT JOIN UNNEST(FLATTEN(b.x)) v ON TRUE";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":1,"v":null})]
    );
}

#[test]
fn implicit_array_from_items_follow_outer_rows() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT id,element FROM (SELECT 1 id,[2,3] arr UNION ALL SELECT 2,[7]) t, t.arr element ORDER BY id,element";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"element":2}),
            json!({"id":1,"element":3}),
            json!({"id":2,"element":7})
        ]
    );
    let sql = "SELECT t.id FROM (SELECT 2 id UNION ALL SELECT 1) t ORDER BY t.id";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"id":1}), json!({"id":2})]
    );
}

#[test]
fn indexed_array_paths_index_each_list() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT FLATTEN([STRUCT([1,2,3] AS a), STRUCT([4,5])].a[OFFSET(1)]) AS v",
            json!([2, 5]),
        ),
        (
            "SELECT FLATTEN([STRUCT([STRUCT(1 AS x), STRUCT(2)] AS a), STRUCT([STRUCT(3), STRUCT(4)])].a[ORDINAL(2)].x) AS v",
            json!([2, 4]),
        ),
        (
            "SELECT FLATTEN([STRUCT([1,2,3] AS a), STRUCT([4,5])].a[SAFE_OFFSET(2)]) AS v",
            json!([3, null]),
        ),
        (
            "SELECT FLATTEN(t.a[OFFSET(1)]) AS v FROM (SELECT [STRUCT([1,2] AS a), STRUCT([3,4])] AS t)",
            json!([2, 4]),
        ),
    ] {
        assert_eq!(
            engine.query("p", sql, &json!({})).unwrap().rows,
            vec![json!({"v":expected})],
            "{sql}"
        );
    }
    assert!(
        engine
            .query(
                "p",
                "SELECT FLATTEN([STRUCT([1] AS a), STRUCT([])].a[OFFSET(0)])",
                &json!({})
            )
            .is_err()
    );
}
