use bq_engine::Engine;
use serde_json::json;

#[test]
fn decorated_loads_survive_restart_and_untracked_writes_fail_closed() {
    let path = std::env::temp_dir().join(format!("bq-partition-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":schema,"timePartitioning":{"type":"DAY"}})).unwrap();
        for (table, n) in [("t$20190809", 1), ("t$20190810", 2)] {
            engine
                .write_job_rows(
                    "p",
                    "d",
                    table,
                    &schema,
                    &[json!({"n":n})],
                    &json!({"writeDisposition":"WRITE_APPEND"}),
                )
                .unwrap();
        }
        assert_eq!(
            engine.get_table("p", "d", "t").unwrap()["schema"]["fields"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        let sql = format!(
            "{} WHERE CAST(_PARTITIONTIME AS DATE) = DATE '2019-08-10'",
            engine.ingestion_partition_source("p", "d", "t").unwrap()
        );
        let mut rows = 0;
        engine
            .stream_native("p", &sql, &json!({}), |batch| {
                rows += batch.num_rows();
                Ok(())
            })
            .unwrap();
        assert_eq!(rows, 1);
        engine
            .write_job_rows(
                "p",
                "d",
                "t$20190811",
                &schema,
                &[json!({"n":4})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap();
        assert!(
            engine
                .stream_native("p", &sql, &json!({}), |_| Ok(()))
                .is_err()
        );
        engine.insert("p", "d", "t", &[json!({"n":3})]).unwrap();
        assert!(engine.ingestion_partition_source("p", "d", "t").is_err());
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn missing_span_is_detected_after_restart() {
    let path = std::env::temp_dir().join(format!("bq-partition-corrupt-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":schema,"timePartitioning":{"type":"DAY"}})).unwrap();
        engine
            .write_job_rows(
                "p",
                "d",
                "t$20190809",
                &schema,
                &[json!({"n":1})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap();
    }
    {
        let db = duckdb::Connection::open(&path).unwrap();
        db.execute_batch("DELETE FROM bq_partition_spans").unwrap();
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        assert!(engine.ingestion_partition_source("p", "d", "t").is_err());
    }
    std::fs::remove_file(path).unwrap();
}
