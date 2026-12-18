use bq_engine::Engine;
use serde_json::json;

#[test]
fn distinct_counts_only_extreme_key_ties() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT COUNT(DISTINCT v HAVING MAX k) AS hi, COUNT(DISTINCT v HAVING MIN k) AS lo FROM UNNEST([STRUCT(1 AS v, 5 AS k), STRUCT(1 AS v, 5 AS k), STRUCT(2 AS v, 5 AS k), STRUCT(3 AS v, 2 AS k), STRUCT(CAST(NULL AS INT64) AS v, 2 AS k), STRUCT(9 AS v, CAST(NULL AS INT64) AS k)])";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"hi":2,"lo":1})]);
    assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
    let sql = "SELECT COUNT(DISTINCT v HAVING MAX k) AS n FROM UNNEST([STRUCT(1 AS v, 1.0 AS k), STRUCT(2 AS v, CAST('NaN' AS FLOAT64) AS k)])";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":0})]
    );
    let sql = "SELECT COUNT(DISTINCT v HAVING MAX k) AS n FROM UNNEST([STRUCT(-0.0 AS v, 1 AS k), STRUCT(0.0 AS v, 1 AS k), STRUCT(CAST('NaN' AS FLOAT64) AS v, 1 AS k), STRUCT(CAST('NaN' AS FLOAT64) AS v, 1 AS k)])";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":2})]
    );
    let sql = "SELECT COUNT(DISTINCT v HAVING MAX k) AS n FROM UNNEST([STRUCT(TRUE AS v, 1.0 AS k), STRUCT(FALSE AS v, 1.0 AS k), STRUCT(TRUE AS v, 1.0 AS k)])";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":2})]
    );
    let sql = "SELECT COUNT(DISTINCT v HAVING MAX k) AS n FROM UNNEST([STRUCT(1 AS v, TRUE AS k), STRUCT(2 AS v, FALSE AS k)])";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":1})]
    );
}
