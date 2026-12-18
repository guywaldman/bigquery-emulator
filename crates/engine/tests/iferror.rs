use bq_engine::Engine;
use serde_json::json;

#[test]
fn catches_errors_but_preserves_null() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT IFERROR(CAST('bad' AS INT64), 7) AS a, IFERROR(CAST(NULL AS INT64), 7) AS b, IFERROR(3, 7) AS c", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":7,"b":null,"c":3})]);
    let result = engine
        .query(
            "p",
            "SELECT NULLIFERROR(CAST('bad' AS INT64)) AS a, NULLIFERROR(3) AS b",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"a":null,"b":3})]);
    let result = engine
        .query(
            "p",
            "SELECT IFERROR(1/0, 7) AS a, NULLIFERROR(1/0) AS b, IFERROR(3/1, 1/0) AS c",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"a":7.0,"b":null,"c":3.0})]);
    let result = engine
        .query(
            "p",
            "SELECT IFERROR(x / (x - 1), 7) AS v FROM UNNEST([0, 1, 2]) AS x ORDER BY x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"v":0.0}), json!({"v":7.0}), json!({"v":2.0})]
    );
}
