use bq_engine::Engine;
use serde_json::json;

#[test]
fn array_agg_null_clauses() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT ARRAY_LENGTH(ARRAY_AGG(x IGNORE NULLS)) AS n FROM UNNEST([1,NULL,2]) x",
            2,
        ),
        (
            "SELECT ARRAY_LENGTH(ARRAY_AGG(x RESPECT NULLS)) AS n FROM UNNEST([1,NULL,2]) x",
            3,
        ),
        (
            "SELECT ARRAY_LENGTH(ARRAY_AGG(DISTINCT x IGNORE NULLS ORDER BY x LIMIT 1)) AS n FROM UNNEST([1,NULL,2,1]) x",
            1,
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["n"], expected, "{sql}");
    }
    let result = engine
        .query(
            "p",
            "SELECT ARRAY_AGG(x LIMIT 0) IS NULL AS empty FROM UNNEST([1,2]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["empty"], true);
}
