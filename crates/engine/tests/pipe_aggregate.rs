use bq_engine::Engine;
use serde_json::json;
#[test]
fn pipe_aggregate_group_and_order() {
    let e = Engine::open(None).unwrap();
    let sql = "FROM UNNEST([1,1,2]) x |> AGGREGATE COUNT(*) AS n GROUP AND ORDER BY x DESC";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows, vec![json!({"x":2,"n":1}), json!({"x":1,"n":2})]);
    let r = e
        .query(
            "p",
            "FROM UNNEST([1,2]) x |> AGGREGATE SUM(x) AS total",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["total"], 3);
}

#[test]
fn pipe_in_subquery_and_set_operation() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT x FROM (FROM UNNEST([1,2]) x |> WHERE x > 1)",
        "(SELECT 2 AS x) UNION ALL (FROM UNNEST([1,2]) x |> WHERE x > 1)",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert!(r.rows.iter().all(|v| v["x"] == 2));
    }
}

#[test]
fn pipe_set_preserves_columns_and_uses_input_values() {
    let e = Engine::open(None).unwrap();
    let sql = "FROM (SELECT 2 AS x, 3 AS y) |> SET x = x * 10, y = x + y";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"x":20,"y":5}));
}

#[test]
fn pipe_join_using() {
    let e = Engine::open(None).unwrap();
    let sql = "FROM (SELECT 1 AS x, 'a' AS v) |> JOIN (SELECT 1 AS x, 'b' AS w) t USING (x)";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"x":1,"v":"a","w":"b"}));
}

#[test]
fn aggregate_suffix_orders_groups_by_aggregate() {
    let e = Engine::open(None).unwrap();
    let sql = "FROM (SELECT 1 AS k,'a' AS v UNION ALL SELECT 2,'a' UNION ALL SELECT 3,'b') |> AGGREGATE COUNT(*) AS n DESC GROUP BY v";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"v":"a","n":2}), json!({"v":"b","n":1})]
    );
}
