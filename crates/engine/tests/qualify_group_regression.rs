use bq_engine::Engine;
use serde_json::json;
#[test]
fn qualify_rank_orders_grouped_sum() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT o FROM (SELECT 1 AS o,1 AS i UNION ALL SELECT 2,2 UNION ALL SELECT 3,3) GROUP BY o QUALIFY RANK() OVER (ORDER BY SUM(i)) > 1";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"o":2}), json!({"o":3})]
    );
}

#[test]
fn correlation_guard_accepts_quoted_order_column() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CORR(x,y) OVER (ORDER BY `i` ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS c FROM (SELECT 1 AS i, 1 AS x, 1 AS y)";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"c":null})]
    );
}
