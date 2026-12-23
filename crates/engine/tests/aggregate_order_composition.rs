use bq_engine::Engine;
use serde_json::json;

#[test]
fn order_by_composed_aggregates() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT k, SUM(v) AS total FROM UNNEST([STRUCT('a' AS k, 10 AS v), ('b', 1), ('b', 2)]) GROUP BY k ORDER BY SUM(v)+COUNT(*)";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"k":"b","total":3}), json!({"k":"a","total":10})]
    );
}
