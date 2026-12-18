use bq_engine::Engine;
use serde_json::json;

#[test]
fn timestamp_add_dynamic_interval() {
    let engine = Engine::open(None).unwrap();
    for part in ["DAY", "SECOND"] {
        let sql = format!(
            "SELECT TIMESTAMP_ADD(TIMESTAMP '2025-01-01 00:00:00.123456 UTC', INTERVAL x {part}) AS ts FROM UNNEST([0,1,2]) AS x ORDER BY x"
        );
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows.len(), 3);
        assert_ne!(result.rows[0]["ts"], result.rows[1]["ts"]);
        assert_ne!(result.rows[1]["ts"], result.rows[2]["ts"]);
    }
}

#[test]
fn time_from_timestamp() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            r#"SELECT TIME(TIMESTAMP "2016-12-05 12:41:09") AS value"#,
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["value"], "12:41:09");
}
