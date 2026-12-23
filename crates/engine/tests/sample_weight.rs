use bq_engine::Engine;
use serde_json::json;

#[test]
fn weighted_samples_preserve_counts_and_values() {
    let engine = Engine::open(None).unwrap();
    let query = "SELECT COUNT(*) n, MIN(w) lo, MAX(w) hi FROM (SELECT x FROM UNNEST([1,2,3,4]) x) TABLESAMPLE RESERVOIR(2 ROWS) WITH WEIGHT AS w";
    let result = engine.query("p", query, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"n":2,"lo":2.0,"hi":2.0})]);
    let query = "SELECT x, weight FROM (SELECT x FROM UNNEST([1,2]) x) TABLESAMPLE BERNOULLI(100 PERCENT) WITH WEIGHT ORDER BY x";
    let result = engine.query("p", query, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"x":1,"weight":1.0}), json!({"x":2,"weight":1.0})]
    );
    let query = "SELECT COUNT(*) n FROM (SELECT x FROM UNNEST([1,2]) x) TABLESAMPLE BERNOULLI(0 PERCENT) WITH WEIGHT";
    let result = engine.query("p", query, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"n":0})]);
    let query = "SELECT MIN(w) lo FROM (SELECT x FROM UNNEST([1,2]) x) TABLESAMPLE RESERVOIR(10 ROWS) WITH WEIGHT w";
    let result = engine.query("p", query, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"lo":1.0})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT * FROM (SELECT 1 AS weight) TABLESAMPLE BERNOULLI(100 PERCENT) WITH WEIGHT",
                &json!({})
            )
            .is_err()
    );
    let nested = "SELECT w1, w2 FROM (SELECT * FROM (SELECT 1 AS x) TABLESAMPLE BERNOULLI(100 PERCENT) WITH WEIGHT w1) TABLESAMPLE BERNOULLI(100 PERCENT) WITH WEIGHT w2";
    let result = engine.query("p", nested, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"w1":1.0,"w2":1.0})]);
}
