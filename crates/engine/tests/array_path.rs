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
