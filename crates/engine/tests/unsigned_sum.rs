use bq_engine::Engine;
use serde_json::json;

#[test]
fn unsigned_sum_preserves_type_and_checks_overflow() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT SUM(x) AS s, SUM(DISTINCT x) AS d FROM UNNEST([CAST(1 AS UINT64), CAST(1 AS UINT64), CAST(2 AS UINT64)]) x";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"s":4,"d":3})]);
    assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
    let sql = "SELECT SUM(x) AS s FROM UNNEST([CAST(NULL AS UINT64)]) x";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"s":null})]
    );
    let sql =
        "SELECT SUM(x) FROM UNNEST([CAST('18446744073709551615' AS UINT64), CAST(1 AS UINT64)]) x";
    assert_eq!(
        engine
            .query("p", sql, &json!({}))
            .err()
            .unwrap()
            .to_string(),
        "UINT64 sum overflow: 18446744073709551616"
    );
}
