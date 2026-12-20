use bq_engine::Engine;
use serde_json::json;

#[test]
fn pipe_alias_pivot_unpivot_and_sample() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT 1 AS k, 'a' AS v |> AS t |> SELECT t.k AS k, t.v AS v";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"k":1,"v":"a"})]
    );
    let sql = "SELECT 'a' AS k, 1 AS v |> PIVOT(SUM(v) FOR k IN ('a', 'b'))";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":1,"b":null})]
    );
    let sql = "SELECT 1 AS a, 2 AS b |> UNPIVOT (v FOR k IN (a,b)) |> ORDER BY k";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"k":"a","v":1}), json!({"k":"b","v":2})]
    );
    let sql = "SELECT x FROM UNNEST([1,2,3]) x |> TABLESAMPLE RESERVOIR (2 ROWS) |> AGGREGATE COUNT(*) AS n";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":2})]
    );
}
