use bq_engine::Engine;
use serde_json::json;

#[test]
fn having_filters_keys_before_skipping_null_values() {
    let e = Engine::open(None).unwrap();
    let r=e.query("p", "SELECT ANY_VALUE(v HAVING MAX k) AS hi, ANY_VALUE(v HAVING MIN k) AS lo FROM UNNEST([STRUCT(1 AS k, 'low' AS v), STRUCT(2 AS k, CAST(NULL AS STRING) AS v)])", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"hi":null,"lo":"low"})]);
    let r=e.query("p", "SELECT ANY_VALUE(v HAVING MAX k) AS hi FROM UNNEST([STRUCT(2 AS k, CAST(NULL AS STRING) AS v), STRUCT(2 AS k, 'present' AS v), STRUCT(1 AS k, 'low' AS v)])", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"hi":"present"})]);
}

#[test]
fn having_nan_and_range_keys_follow_sql_ordering() {
    let e = Engine::open(None).unwrap();
    let r=e.query("p", "SELECT ANY_VALUE(v HAVING MAX k) AS hi, ANY_VALUE(v HAVING MIN k) AS lo FROM UNNEST([STRUCT(1.0 AS k, 'a' AS v), STRUCT(CAST('NaN' AS FLOAT64) AS k, 'b' AS v)])", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"hi":null,"lo":null})]);
    let r=e.query("p", "SELECT ANY_VALUE(v HAVING MAX k) AS hi, ANY_VALUE(v HAVING MIN k) AS lo FROM UNNEST([STRUCT(RANGE<DATE> '[2020-01-01, 2021-01-01)' AS k, 1 AS v), STRUCT(RANGE<DATE> '[UNBOUNDED, 2020-01-01)' AS k, 2 AS v)])", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"hi":1,"lo":2})]);
}
