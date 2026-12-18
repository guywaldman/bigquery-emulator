use bq_engine::Engine;
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn load_history_is_isolated_and_invalidated_by_untracked_writes() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    for table in ["a", "b"] {
        engine
            .create_table(
                "p",
                "d",
                json!({"tableReference":{"tableId":table},"schema":schema}),
            )
            .unwrap();
    }
    engine
        .write_job_rows(
            "p",
            "d",
            "a",
            &schema,
            &[json!({"n":1})],
            &json!({"writeDisposition":"WRITE_APPEND"}),
        )
        .unwrap();
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    engine
        .write_job_rows(
            "p",
            "d",
            "a",
            &schema,
            &[json!({"n":2})],
            &json!({"writeDisposition":"WRITE_APPEND"}),
        )
        .unwrap();
    engine.insert("p", "d", "b", &[json!({"n":9})]).unwrap();
    assert_eq!(
        engine
            .historical_snapshot("p", "d", "a", at)
            .unwrap()
            .unwrap()
            .total_rows,
        1
    );
    engine.insert("p", "d", "a", &[json!({"n":3})]).unwrap();
    assert!(
        engine
            .historical_snapshot("p", "d", "a", at)
            .unwrap()
            .is_none()
    );
}

#[test]
fn history_evicts_oldest_and_keeps_new_versions() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"t"},"schema":schema}),
        )
        .unwrap();
    engine
        .write_job_rows(
            "p",
            "d",
            "t",
            &schema,
            &[json!({"n":0})],
            &json!({"writeDisposition":"WRITE_APPEND"}),
        )
        .unwrap();
    let first = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    for n in 1..=64 {
        engine
            .write_job_rows(
                "p",
                "d",
                "t",
                &schema,
                &[json!({"n":n})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap();
    }
    let latest = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    assert!(
        engine
            .historical_snapshot("p", "d", "t", first)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        engine
            .historical_snapshot("p", "d", "t", latest)
            .unwrap()
            .unwrap()
            .total_rows,
        65
    );
}
