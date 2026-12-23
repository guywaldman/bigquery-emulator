use bq_engine::Engine;
use serde_json::json;

#[test]
fn sums_and_averages_arrays_by_position() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT [1,1,1,NULL] AS a UNION ALL SELECT [3,3,NULL,NULL] UNION ALL SELECT [10,NULL,NULL,NULL]) SELECT ELEMENTWISE_SUM(a) AS s, ELEMENTWISE_AVG(a) AS v FROM t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["s"], json!([14, 4, 1, null]));
    assert_eq!(
        result.rows[0]["v"],
        json!([4.666666666666667, 2.0, 1.0, null])
    );
    let sql = "SELECT ELEMENTWISE_SUM(a) AS s FROM UNNEST([CAST(NULL AS ARRAY<INT64>), CAST(NULL AS ARRAY<INT64>)]) AS a";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert!(result.rows[0]["s"].is_null());
}

#[test]
fn groups_and_length_mismatch() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS g, [1,2] AS a UNION ALL SELECT 1, [3,4] UNION ALL SELECT 2, [5,6]) SELECT g, ELEMENTWISE_SUM(a) AS s FROM t GROUP BY g ORDER BY g";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"g":1,"s":[4,6]}), json!({"g":2,"s":[5,6]})]
    );
    let sql = "WITH t AS (SELECT [1,2] AS a UNION ALL SELECT [3]) SELECT ELEMENTWISE_SUM(a) FROM t";
    assert!(e.query("p", sql, &json!({})).is_err());
    let sql = "WITH t AS (SELECT [1,2] AS a UNION ALL SELECT [1,2]) SELECT ELEMENTWISE_SUM(DISTINCT a) AS s FROM t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["s"], json!([1, 2]));
}

#[test]
fn decimal_sum_and_average_are_exact() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT [NUMERIC '0.1'] AS a UNION ALL SELECT [NUMERIC '0.2']) SELECT ELEMENTWISE_SUM(a) AS s FROM t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["s"], json!(["0.300000000"]));
    let sql = "WITH t AS (SELECT [NUMERIC '0.1'] AS a) SELECT ELEMENTWISE_AVG(a) AS v FROM t";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows[0]["v"],
        json!(["0.100000000"])
    );
}

#[test]
fn window_elementwise_aggregation() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS i, [1,2] AS a UNION ALL SELECT 2, [3,4]) SELECT i, ELEMENTWISE_SUM(a) OVER (ORDER BY i ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS s, ELEMENTWISE_AVG(a) OVER () AS v FROM t ORDER BY i";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"i":1,"s":[1,2],"v":[2.0,3.0]}),
            json!({"i":2,"s":[4,6],"v":[2.0,3.0]})
        ]
    );
}

#[test]
fn aggregate_having_min_and_distinct() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS k, [1,2] AS a UNION ALL SELECT 1, [1,2] UNION ALL SELECT 1, [3,4] UNION ALL SELECT 2, [9,9]) SELECT ELEMENTWISE_SUM(a HAVING MIN k) AS s, ELEMENTWISE_SUM(DISTINCT a HAVING MIN k) AS d, ELEMENTWISE_AVG(a HAVING MAX k) AS v FROM t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0], json!({"s":[5,8],"d":[4,6],"v":[9.0,9.0]}));
}

#[test]
fn bignumeric_and_interval_elementwise_sum() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT [BIGNUMERIC '1.00000000000000000000000000000000000001', CAST(NULL AS BIGNUMERIC)] AS a UNION ALL SELECT [BIGNUMERIC '2', CAST(NULL AS BIGNUMERIC)]) SELECT ELEMENTWISE_SUM(a) AS s, ELEMENTWISE_AVG(a) AS v FROM t";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows[0]["s"][0]["__bq_bignumeric"],
        "3.00000000000000000000000000000000000001"
    );
    assert_eq!(
        r.rows[0]["v"][0]["__bq_bignumeric"],
        "1.50000000000000000000000000000000000001"
    );
    assert!(r.rows[0]["s"][1].is_null());
    let sql = "WITH t AS (SELECT [INTERVAL 1 DAY] AS a UNION ALL SELECT [INTERVAL 2 DAY]), sums AS (SELECT ELEMENTWISE_SUM(a) AS s FROM t) SELECT EXTRACT(DAY FROM s[OFFSET(0)]) AS days FROM sums";
    assert_eq!(e.query("p", sql, &json!({})).unwrap().rows[0]["days"], 3);
}

#[test]
fn interval_elementwise_average_preserves_components() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT [INTERVAL 1 MONTH, CAST(NULL AS INTERVAL)] a UNION ALL SELECT [INTERVAL 2 MONTH, CAST(NULL AS INTERVAL)]), avgs AS (SELECT ELEMENTWISE_AVG(a) v FROM t) SELECT EXTRACT(MONTH FROM v[OFFSET(0)]) AS months, EXTRACT(DAY FROM v[OFFSET(0)]) AS days, v[OFFSET(1)] IS NULL AS empty FROM avgs";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"months":1,"days":15,"empty":true})]
    );
}
