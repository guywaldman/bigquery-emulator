use bq_engine::Engine;
use serde_json::json;

#[test]
fn googlesql_results_preserve_null_array_elements() {
    let engine = Engine::open(None).unwrap();
    for sql in [
        "SELECT [1,NULL] AS a",
        "SELECT ARRAY_AGG(x RESPECT NULLS) AS a FROM UNNEST([1,NULL]) x",
        "DECLARE x ARRAY<INT64> DEFAULT [1,NULL]; SELECT x AS a",
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.rows[0]["a"], json!([1, null]), "{sql}");
    }
}
