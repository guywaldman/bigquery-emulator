use bq_engine::Engine;
use serde_json::json;
#[test]
fn min_max_with_having_min_max() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT MIN(v HAVING MAX k) AS a, MAX(v HAVING MAX k) AS b, MIN(v HAVING MIN k) AS c, MAX(v HAVING MIN k) AS d FROM (SELECT 5 v, 2 k UNION ALL SELECT 3, 2 UNION ALL SELECT 8, 1 UNION ALL SELECT 7, 1 UNION ALL SELECT 100, NULL)";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows[0], json!({"a":3,"b":5,"c":7,"d":8}));
    let r=e.query("p","SELECT MAX(v HAVING MAX k) AS x FROM (SELECT 1 v, CAST('NaN' AS FLOAT64) k UNION ALL SELECT 2, 1.0)",&json!({})).unwrap();
    assert!(r.rows[0]["x"].is_null());
}

#[test]
fn aggregate_having_range_key() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT MAX(v HAVING MAX k) AS x FROM (SELECT 1 v, RANGE<DATE> '[UNBOUNDED, 2020-01-01)' k UNION ALL SELECT 2, RANGE<DATE> '[2020-01-01, UNBOUNDED)')";
    assert_eq!(e.query("p", sql, &json!({})).unwrap().rows[0]["x"], 2);
}

#[test]
fn extreme_key_with_only_null_values_stays_null() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT MAX(v HAVING MAX k) AS a, MIN(v HAVING MAX k) AS b FROM (SELECT CAST(NULL AS INT64) v, 2 k UNION ALL SELECT 5, 1)";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"a":null,"b":null}));
}

#[test]
fn nan_value_propagates_at_extreme_key() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT IS_NAN(MIN(v HAVING MAX k)) AS a, IS_NAN(MAX(v HAVING MAX k)) AS b FROM (SELECT CAST('NaN' AS FLOAT64) v, 2 k UNION ALL SELECT 1.0, 2)";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"a":true,"b":true}));
}
