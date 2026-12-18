use bq_engine::Engine;
use serde_json::json;
#[test]
fn aggregate_expression_in_having() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT k,SUM(v) AS total FROM UNNEST([STRUCT('a' AS k,10 AS v),('b',1),('b',2)]) GROUP BY k HAVING SUM(v)+COUNT(*)=5";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"k":"b","total":3})]
    );
    let sql = "SELECT SUM(x) AS v FROM UNNEST([1,2,3]) x HAVING SUM(x)+COUNT(*)=9";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":6})]
    );
    for order in [
        "SUM(v)+COUNT(*)",
        "total",
        "SUM(v)+COUNT(*) DESC",
        "total DESC",
    ] {
        let sql = format!(
            "SELECT k,SUM(v) AS total FROM UNNEST([STRUCT('a' AS k,10 AS v),('b',1),('b',2),('c',5)]) GROUP BY k HAVING SUM(v)+COUNT(*)>4 ORDER BY {order}"
        );
        let mut expected = vec![
            json!({"k":"b","total":3}),
            json!({"k":"c","total":5}),
            json!({"k":"a","total":10}),
        ];
        if order.ends_with("DESC") {
            expected.reverse();
        }
        assert_eq!(e.query("p", &sql, &json!({})).unwrap().rows, expected);
    }
}
