use bq_engine::Engine;
use serde_json::json;

#[test]
fn reduce_basic_and_null() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ARRAY_REDUCE([1, 2, 3], 0, (a, x) -> a + x) AS x, ARRAY_REDUCE(CAST([] AS ARRAY<INT64>), 42, (a, x) -> a + x) AS y, ARRAY_REDUCE(CAST(NULL AS ARRAY<INT64>), 0, (a, x) -> a + x) AS z", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"x":6,"y":42,"z":null})]);
    let result = engine.query("p", "SELECT ARRAY_REDUCE([NULL, 10, 20], (a, x) -> IFNULL(a, 0) + x) AS x, ARRAY_REDUCE(CAST([] AS ARRAY<INT64>), (a, x) -> a + x) AS y", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"x":30,"y":null})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT ARRAY_REDUCE([1, 2], STRUCT(0 AS s), (a, x) -> STRUCT(a.s + x AS s))",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT ARRAY_REDUCE([1], 0, (a, x) -> (a + x) / 2)",
                &json!({})
            )
            .is_err()
    );
}
