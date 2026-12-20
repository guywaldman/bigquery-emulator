use bq_engine::Engine;
use serde_json::json;

#[test]
fn top_sum_accepts_float_weights_across_value_types() {
    let e = Engine::open(None).unwrap();
    let queries = [
        (
            "SELECT APPROX_TOP_SUM(x,y,3) AS v FROM (SELECT 1 AS x,2.0 AS y) WHERE x < 0",
            json!(null),
        ),
        (
            "SELECT APPROX_TOP_SUM(x,w,2) AS v FROM (SELECT 'a' AS x, 1.5 AS w UNION ALL SELECT 'a', 2.5 UNION ALL SELECT 'b', 1.0)",
            json!([{"value":"a","sum":4.0},{"value":"b","sum":1.0}]),
        ),
        (
            "SELECT APPROX_TOP_SUM(x,w,1) AS v FROM (SELECT 7 AS x, 1.5 AS w)",
            json!([{"value":7,"sum":1.5}]),
        ),
        (
            "SELECT APPROX_TOP_SUM(x,w,1) AS v FROM (SELECT [1,2] AS x, 1.5 AS w)",
            json!([{"value":[1,2],"sum":1.5}]),
        ),
    ];
    for (q, expected) in queries {
        assert_eq!(
            e.query("p", q, &json!({})).unwrap().rows[0]["v"],
            expected,
            "{q}"
        );
    }
}
