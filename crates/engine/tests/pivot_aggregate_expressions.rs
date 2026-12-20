use bq_engine::Engine;
use serde_json::json;

#[test]
fn pivot_aggregates_preserve_names_and_expression_types() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT * FROM (SELECT x, y, z FROM UNNEST([STRUCT(1 AS x, 100 AS y, 1010 AS z), STRUCT(1 AS x, 100 AS y, 1020 AS z), STRUCT(1 AS x, 101 AS y, 1005 AS z)])) PIVOT(SUM(z-1000) AS s, AVG(z-1000) AS a, MIN(z-1000) AS lo, MAX(z-1000) AS hi FOR y IN (100,101))";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"x":1,"s_100":30,"a_100":15.0,"lo_100":10,"hi_100":20,"s_101":5,"a_101":5.0,"lo_101":5,"hi_101":5})
        ]
    );
    assert_eq!(r.schema["fields"][1]["type"], "INTEGER");
}

#[test]
fn pivot_array_aggregate_order_and_nulls() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT * FROM (SELECT x,y,z FROM UNNEST([STRUCT(1 AS x, 100 AS y, 4 AS z),STRUCT(1 AS x, 100 AS y, 3 AS z),STRUCT(1 AS x, 100 AS y, CAST(NULL AS INT64) AS z)])) PIVOT(ARRAY_AGG(z IGNORE NULLS ORDER BY MOD(z,3), z DESC) FOR y IN (100))";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"x":1,"_100":[3,4]})]
    );
}

#[test]
fn pivot_numeric_average_retains_precision() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT * FROM (SELECT k, v FROM UNNEST([STRUCT('a' AS k, NUMERIC '9007199254740992' AS v), STRUCT('a' AS k, NUMERIC '9007199254740994' AS v)])) PIVOT(AVG(v) FOR k IN ('a'))";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.rows[0]["a"], "9007199254740993.000000000");
}

#[test]
fn pivot_array_ignore_nulls_applies_limit_after_filter() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT * FROM (SELECT k, v FROM UNNEST([STRUCT('a' AS k, CAST(NULL AS INT64) AS v),STRUCT('a' AS k, 1 AS v),STRUCT('a' AS k, 2 AS v),STRUCT('b' AS k, CAST(NULL AS INT64) AS v)])) PIVOT(ARRAY_AGG(v IGNORE NULLS ORDER BY v LIMIT 1) FOR k IN ('a','b','c'))";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":[1],"b":null,"c":null})]
    );
}

#[test]
fn pivot_bit_aggregates() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT * FROM (SELECT k,v FROM UNNEST([STRUCT('a' AS k, 3 AS v),STRUCT('a' AS k, 6 AS v)])) PIVOT(BIT_AND(v) AS both, BIT_OR(v) AS either, BIT_XOR(v) AS exclusive FOR k IN ('a'))";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"both_a":2,"either_a":7,"exclusive_a":5})]
    );
}

#[test]
fn pivot_sum_promotes_int32_and_uint32() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT TYPEOF(signed_a) AS s, signed_a, TYPEOF(unsigned_a) AS u, unsigned_a FROM (SELECT k, i, u FROM UNNEST([STRUCT('a' AS k, CAST(2147483647 AS INT32) AS i, CAST(4294967295 AS UINT32) AS u),STRUCT('a' AS k, CAST(1 AS INT32) AS i, CAST(1 AS UINT32) AS u)])) PIVOT(SUM(i) AS signed, SUM(u) AS unsigned FOR k IN ('a'))";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"s":"INT64","signed_a":2147483648i64,"u":"UINT64","unsigned_a":4294967296u64})]
    );
}

#[test]
fn volatile_pivot_aggregate_fails_closed() {
    let e = Engine::open(None).unwrap();
    let sql =
        "SELECT * FROM (SELECT 1 AS k) PIVOT(SUM(RAND()) AS a, SUM(RAND()) AS b FOR k IN (1))";
    assert!(e.query("p", sql, &json!({})).is_err());
}
