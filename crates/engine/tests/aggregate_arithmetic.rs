use serde_json::json;

#[test]
fn arithmetic_with_aggregates() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT SUM(x)+1 AS v FROM UNNEST([1,2]) x", json!(4)),
        (
            "-- comment\nWITH t AS (SELECT 1 AS x UNION ALL SELECT 2) SELECT\nSUM(x)+1 AS `total value` FROM t",
            json!(4),
        ),
        (
            "SELECT SUM(x)+1e0 AS v FROM UNNEST([1.0,2.0]) x",
            json!(4.0),
        ),
        ("SELECT SUM(x)*2.0 AS v FROM UNNEST([1,2]) x", json!(6.0)),
        ("SELECT AVG(x)*2 AS v FROM UNNEST([1,2]) x", json!(3.0)),
        (
            "SELECT SUM(x)*100/COUNT(*) AS v FROM UNNEST([1,2]) x",
            json!(150.0),
        ),
        ("SELECT SUM(x)+1*2 AS v FROM UNNEST([1,2]) x", json!(5)),
        (
            "SELECT SUM(x)+1 AS v FROM UNNEST([CAST('1.5' AS BIGNUMERIC), CAST('2.5' AS BIGNUMERIC)]) x",
            json!({"__bq_bignumeric": "5"}),
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        let value = result.rows[0].as_object().unwrap().values().next().unwrap();
        assert_eq!(*value, expected, "{sql}");
    }
}
