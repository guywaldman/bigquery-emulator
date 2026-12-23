use bq_engine::Engine;
use serde_json::json;

#[test]
fn array_agg_having_filters_before_order_and_limit() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT ARRAY_AGG(v HAVING MIN k ORDER BY v DESC LIMIT 2) a, ARRAY_AGG(v IGNORE NULLS HAVING MAX k ORDER BY v) b FROM UNNEST([STRUCT(1 AS k, 1 AS v), STRUCT(1, 3), STRUCT(1, 2), STRUCT(2, CAST(NULL AS INT64)), STRUCT(2, 5)])", &json!({})).unwrap();
    assert_eq!(result.rows[0], json!({"a":[3,2],"b":[5]}));
    let result = e.query("p", "SELECT ARRAY_AGG(v HAVING MIN k) a FROM UNNEST([STRUCT(CAST(NULL AS INT64) AS k, 1 AS v)])", &json!({})).unwrap();
    assert_eq!(result.rows[0], json!({"a":null}));
    let result = e
        .query(
            "p",
            "SELECT ARRAY_AGG(v HAVING MIN k LIMIT 0) a FROM UNNEST([STRUCT(1 AS k, 2 AS v)])",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0], json!({"a":null}));
    let result = e.query("p", "SELECT ARRAY_AGG(v HAVING MIN k ORDER BY v) a FROM UNNEST([STRUCT(BIGNUMERIC '2' AS k, 3 AS v), STRUCT(BIGNUMERIC '1' AS k, 2 AS v), STRUCT(BIGNUMERIC '1' AS k, 1 AS v)])", &json!({})).unwrap();
    assert_eq!(result.rows[0], json!({"a":[1,2]}));
}
