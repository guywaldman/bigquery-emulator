use serde_json::json;
#[test]
fn array_functions() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT ARRAY_LENGTH(ARRAY<INT64>[]) AS v", json!(0)),
        ("SELECT ARRAY_FIRST([10,20,30]) AS v", json!(10)),
        (
            "SELECT ARRAY_FIRST(CAST(NULL AS ARRAY<INT64>)) AS v",
            json!(null),
        ),
        ("SELECT ARRAY_LAST([10,20,30]) AS v", json!(30)),
        (
            "SELECT ARRAY_CONCAT([1,2], CAST(NULL AS ARRAY<INT64>)) IS NULL AS v",
            json!(true),
        ),
        (
            "SELECT ARRAY_LENGTH(ARRAY_CONCAT([1,2],[3,4])) AS v",
            json!(4),
        ),
        (
            "SELECT COUNT(*) AS v FROM UNNEST([STRUCT(1 AS id,ARRAY<INT64>[] AS vals)]) s LEFT JOIN UNNEST(s.vals) v ON TRUE",
            json!(1),
        ),
        (
            "SELECT SUM(i) AS v FROM UNNEST([10,20,30]) WITH OFFSET i",
            json!("3"),
        ),
        (
            "SELECT SUM(`item` * `idx`) AS v FROM UNNEST([10,20,30]) AS `item` WITH OFFSET AS `idx`",
            json!("80"),
        ),
        (
            "SELECT SUM(x*i) AS v FROM UNNEST([10,20,30]) x WITH OFFSET i",
            json!("80"),
        ),
        (
            "SELECT SUM(x*i) AS v FROM UNNEST([STRUCT([10,20,30] AS vals)]) s CROSS JOIN UNNEST(s.vals) AS x WITH OFFSET AS i",
            json!("80"),
        ),
        (
            "SELECT COUNT(*) AS v FROM UNNEST([3,4]) x WITH OFFSET WHERE x > 0",
            json!(2),
        ),
        (
            "SELECT SUM(v) AS v FROM (SELECT LAST_VALUE(x IGNORE NULLS) OVER(ORDER BY i) v FROM UNNEST([1,NULL,3]) x WITH OFFSET i)",
            json!("5"),
        ),
        (
            "SELECT COUNT(*) AS v FROM UNNEST([1,2,3]) a LEFT JOIN UNNEST([2,3]) b ON a=b WHERE b IS NULL",
            json!(1),
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
    for function in ["ARRAY_FIRST", "ARRAY_LAST"] {
        let sql = format!("SELECT {function}(ARRAY<INT64>[])");
        assert!(engine.query("p", &sql, &json!({})).is_err(), "{sql}");
    }
}
