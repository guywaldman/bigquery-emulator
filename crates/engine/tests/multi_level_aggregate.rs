use bq_engine::Engine;
use serde_json::json;

#[test]
fn shared_inner_group_aggregation() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT SUM(MAX(x) GROUP BY k) AS s, AVG(MAX(x) GROUP BY k) AS a FROM UNNEST([STRUCT(1 AS k, 10 AS x), (1,20), (2,30)])";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"s":50,"a":25.0})]
    );
    let q = "SELECT g, SUM(MAX(x) GROUP BY k) AS s FROM UNNEST([STRUCT('a' AS g, 1 AS k, 10 AS x), ('a',1,20), ('b',1,30), ('b',2,4)]) GROUP BY g ORDER BY g";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"g":"a","s":20}), json!({"g":"b","s":34})]
    );
    let q = "SELECT g, SUM(MAX(x) GROUP BY k) AS s FROM UNNEST([STRUCT('a' AS g, 1 AS k, 10 AS x), ('a',1,20), ('b',1,30), ('b',2,4)]) GROUP BY ALL ORDER BY g";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"g":"a","s":20}), json!({"g":"b","s":34})]
    );
    let q = "SELECT SUM(MAX(x) GROUP BY k) AS s, COUNT(MAX(x) GROUP BY k) AS n FROM (SELECT 1 AS k, 2 AS x WHERE FALSE)";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"s":null,"n":0})]
    );
    let q = "SELECT g, SUM(g + k + MAX(x) GROUP BY k) AS s FROM UNNEST([STRUCT(1 AS g, 1 AS k, 10 AS x), (1,1,20), (2,1,30), (2,2,4)]) GROUP BY g ORDER BY g";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"g":1,"s":22}), json!({"g":2,"s":41})]
    );
}

#[test]
fn invalid_multilevel_aggregates_still_fail() {
    let e = Engine::open(None).unwrap();
    for q in [
        "SELECT SUM(x GROUP BY k) FROM UNNEST([STRUCT(1 AS k, 2 AS x)])",
        "SELECT SUM(x + MAX(y) GROUP BY k) FROM UNNEST([STRUCT(1 AS k,2 AS x,3 AS y)])",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}

#[test]
fn multi_level_array_aggregate_orders_inner_groups() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ARRAY_AGG(MAX(x) GROUP BY k ORDER BY k DESC) AS a, ARRAY_AGG(MIN(x) IGNORE NULLS GROUP BY k ORDER BY MIN(x) LIMIT 2) AS b FROM UNNEST([STRUCT(1 AS k, 10 AS x), (1,20), (2,30), (3,5)])";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":[5,30,20],"b":[5,10]})]
    );
}

#[test]
fn multi_level_array_distinct_values() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ARRAY_LENGTH(ARRAY_AGG(DISTINCT MAX(x) GROUP BY k)) AS n FROM UNNEST([STRUCT(1 AS k, 10 AS x), (2,10), (3,20)])";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":2})]
    );
}

#[test]
fn multi_level_distinct_order_rejects_different_key() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ARRAY_AGG(DISTINCT MAX(x) GROUP BY k ORDER BY k) FROM UNNEST([STRUCT(1 AS k,2 AS x)])";
    assert!(e.query("p", q, &json!({})).is_err());
}

#[test]
fn multi_level_distinct_order_same_value() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ARRAY_AGG(DISTINCT MAX(x) GROUP BY k ORDER BY MAX(x)) AS a FROM UNNEST([STRUCT(1 AS k,2 AS x),(2,2),(3,1)])";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":[1,2]})]
    );
}

#[test]
fn different_inner_groupings_remain_independent() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT SUM(MAX(x) GROUP BY a) AS x, SUM(MAX(x) GROUP BY b) AS y FROM UNNEST([STRUCT(1 AS a, 1 AS b, 5 AS x), (1,2,10), (2,1,20), (2,2,100)])";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"x":110,"y":120})]
    );
    let q = "SELECT g, SUM(MAX(x) GROUP BY a) AS x, COUNT(MAX(x) GROUP BY b) AS y FROM UNNEST([STRUCT('z' AS g, 1 AS a, 1 AS b, 5 AS x), ('z',1,2,10), ('z',2,1,20), ('y',2,2,1)]) GROUP BY g ORDER BY g";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"g":"y","x":1,"y":1}), json!({"g":"z","x":30,"y":2})]
    );
}

#[test]
fn different_groupings_keep_nulls_and_array_filters_separate() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ARRAY_AGG(MAX(x) RESPECT NULLS GROUP BY a ORDER BY a) AS arr, COUNT(MAX(x) GROUP BY b) AS n FROM UNNEST([STRUCT(1 AS a, 1 AS b, CAST(NULL AS INT64) AS x), (2,1,3), (3,2,5)])";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"arr":[null,3,5],"n":2})]
    );
}

#[test]
fn independently_qualified_group_keys() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT SUM(ANY_VALUE(e1.v) GROUP BY e1.k) AS a, SUM(ANY_VALUE(e2.v) GROUP BY e2.k) AS b FROM UNNEST([STRUCT(1 AS k,10 AS v),(2,20)]) e1 CROSS JOIN UNNEST([STRUCT(1 AS k,2 AS v),(2,4),(3,6)]) e2";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":30,"b":12})]
    );
}
