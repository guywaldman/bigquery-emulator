use bq_engine::Engine;
use serde_json::json;

#[test]
fn reduce_basic_and_null() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ARRAY_REDUCE([1, 2, 3], 0, (a, x) -> a + x) AS x, ARRAY_REDUCE(CAST([] AS ARRAY<INT64>), 42, (a, x) -> a + x) AS y, ARRAY_REDUCE(CAST(NULL AS ARRAY<INT64>), 0, (a, x) -> a + x) AS z", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"x":6,"y":42,"z":null})]);
    let result = engine.query("p", "SELECT ARRAY_REDUCE([NULL, 10, 20], (a, x) -> IFNULL(a, 0) + x) AS x, ARRAY_REDUCE(CAST([] AS ARRAY<INT64>), (a, x) -> a + x) AS y", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"x":30,"y":null})]);
    let result = engine
        .query(
            "p",
            "SELECT ARRAY_REDUCE([1, 2], STRUCT(0 AS s), (a, x) -> STRUCT(a.s + x AS s)) AS result",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["result"], json!({"s":3}));
    let result = engine.query("p", "SELECT ARRAY_REDUCE([10,20,30], STRUCT(0 AS total, 0 AS n), (a,x)->STRUCT(a.total+x, a.n+1)) AS result, ARRAY_REDUCE([10,20,30], STRUCT(0 AS total, 0 AS n), (a,x)->STRUCT(a.total+x, a.n+1), a->a.total/a.n) AS average", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"result":{"total":60,"n":3},"average":20.0})]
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

#[test]
fn reduce_index_and_finishers() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ARRAY_REDUCE([10,20,30], 0, (a,x,i)->a+x*(i+1)) AS a, ARRAY_REDUCE([10,20,30], (a,x,i)->a+x*i, a->a*2) AS b, ARRAY_REDUCE(CAST([] AS ARRAY<INT64>), 5, (a,x)->a+x, a->a*10) AS c, ARRAY_REDUCE(CAST([] AS ARRAY<INT64>), (a,x)->a+x, a->IFNULL(a,999)) AS d", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":140,"b":180,"c":50,"d":null})]);
    let r = e.query("p", "SELECT ARRAY_REDUCE([1,2,3], CAST([] AS ARRAY<INT64>), (a,x)->ARRAY_CONCAT(a,[x])) AS v", &json!({})).unwrap();
    assert_eq!(r.rows[0]["v"], json!([1, 2, 3]));
}

#[test]
fn reduce_ignore_nulls_preserves_initial_and_finisher_semantics() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ARRAY_REDUCE([1,NULL,3], 10, (a,x)->a+x, a->a*2, ignore_nulls => true) AS a, ARRAY_REDUCE([1,NULL,3], 0, (a,x)->a+IFNULL(x,10), ignore_nulls => false) AS b, ARRAY_REDUCE([1,2], 0, (a,x)->a+x, ignore_nulls => CAST(NULL AS BOOL)) AS c, ARRAY_REDUCE([CAST(NULL AS INT64),NULL], (a,x)->a+x, a->IFNULL(a,999), ignore_nulls => true) AS d", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":28,"b":14,"c":null,"d":null})]);
}

#[test]
fn reduce_ignore_nulls_keeps_original_indices() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ARRAY_REDUCE([10,NULL,30], 0, (a,x,i)->a+x*(i+1), ignore_nulls => true) AS a, ARRAY_REDUCE([NULL,10,NULL,20], (a,x,i)->a+x*i, a->a*2, ignore_nulls => true) AS b, ARRAY_REDUCE([CAST(NULL AS INT64),NULL], (a,x,i)->a+x+i, a->IFNULL(a,999), ignore_nulls => true) AS c", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":100,"b":140,"c":null})]);
}

#[test]
fn reduce_allows_implicit_widening_without_narrowing() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ARRAY_REDUCE([1,2,3], 0.5, (a,x)->a+x) AS a, ARRAY_REDUCE([1,2,3], 0.5, (a,x)->x) AS b, ARRAY_REDUCE([1.5,2.5], (a,x,i)->i) AS c", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":6.5,"b":3.0,"c":1.0})]);
    assert!(
        e.query(
            "p",
            "SELECT ARRAY_REDUCE([1,2], 0, (a,x)->(a+x)/2)",
            &json!({})
        )
        .is_err()
    );
}
