use bq_engine::Engine;
use serde_json::json;

#[test]
fn declared_schema_ctas_preserves_types_and_rolls_back() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let sql = "CREATE TABLE d.t (k INT64, label STRING, flag BOOL, score FLOAT64) AS SELECT 1, 'foo', true, 12.0 UNION ALL SELECT 2, 'bar', false, 1.5";
    engine.query("p", sql, &json!({})).unwrap();
    let result = engine
        .query("p", "SELECT * FROM d.t ORDER BY k", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"k":1,"label":"foo","flag":true,"score":12.0}),
            json!({"k":2,"label":"bar","flag":false,"score":1.5})
        ]
    );
    assert!(
        engine
            .query(
                "p",
                "CREATE TABLE d.bad (k INT64 NOT NULL) AS SELECT NULL",
                &json!({})
            )
            .is_err()
    );
    assert!(engine.get_table("p", "d", "bad").is_err());
}
