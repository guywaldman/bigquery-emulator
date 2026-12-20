use bq_engine::Engine;
use serde_json::json;

#[test]
fn concat_aggregate_zero_limit_is_null() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_CONCAT_AGG(a ORDER BY n LIMIT 0) IS NULL AS z, ARRAY_CONCAT_AGG(a ORDER BY n LIMIT 1) AS one FROM UNNEST([STRUCT(1 AS n, [1,2] AS a), STRUCT(2 AS n, [3] AS a)])";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"z":true,"one":[1,2]})]);
}
