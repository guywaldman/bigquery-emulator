use bq_engine::Engine;
use serde_json::json;

#[test]
fn truncate_one_ingestion_partition_atomically() {
    let engine = Engine::open(None).unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER","mode":"REQUIRED"}]});
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":schema,"timePartitioning":{"type":"DAY"}})).unwrap();
    for (day, n) in [("20190809", 1), ("20190810", 2), ("20190809", 3)] {
        engine
            .write_job_rows(
                "p",
                "d",
                &format!("t${day}"),
                &schema,
                &[json!({"n":n})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap();
    }
    assert!(
        engine
            .write_job_rows(
                "p",
                "d",
                "t$20190809",
                &schema,
                &[json!({"n":null})],
                &json!({"writeDisposition":"WRITE_TRUNCATE"})
            )
            .is_err()
    );
    assert_eq!(engine.table_row_count("p", "d", "t").unwrap(), 3);
    engine
        .write_job_rows(
            "p",
            "d",
            "t$20190809",
            &schema,
            &[json!({"n":4})],
            &json!({"writeDisposition":"WRITE_TRUNCATE"}),
        )
        .unwrap();
    let source = engine.ingestion_partition_source("p", "d", "t").unwrap();
    let sql = format!(
        "{source} WHERE (n=2 AND _PARTITIONDATE=DATE '2019-08-10') OR (n=4 AND _PARTITIONDATE=DATE '2019-08-09')"
    );
    let mut count = 0;
    engine
        .stream_native("p", &sql, &json!({}), |batch| {
            count += batch.num_rows();
            Ok(())
        })
        .unwrap();
    assert_eq!(count, 2);
    engine
        .write_job_rows(
            "p",
            "d",
            "t$20190809",
            &schema,
            &[],
            &json!({"writeDisposition":"WRITE_TRUNCATE"}),
        )
        .unwrap();
    assert!(
        engine
            .stream_native("p", &sql, &json!({}), |_| Ok(()))
            .is_err()
    );
    assert_eq!(engine.table_row_count("p", "d", "t").unwrap(), 1);
}

#[test]
fn copy_ingestion_partition_keeps_other_days() {
    let e = Engine::open(None).unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for table in ["src", "dst"] {
        e.create_table("p", "d", json!({"tableReference":{"tableId":table},"schema":schema,"timePartitioning":{"type":"DAY"}})).unwrap();
        for (day, n) in [("20190809", 1), ("20190810", 2)] {
            e.write_job_rows(
                "p",
                "d",
                &format!("{table}${day}"),
                &schema,
                &[json!({"n": if table == "src" {n+10} else {n}})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap();
        }
    }
    e.copy_job_table(
        ("p", "d", "src$20190809"),
        ("p", "d", "dst$20190809"),
        &json!({"writeDisposition":"WRITE_TRUNCATE"}),
    )
    .unwrap();
    let result = e
        .query("p", "SELECT n FROM `p.d.dst` ORDER BY n", &json!({}))
        .unwrap();
    assert_eq!(result.rows, vec![json!({"n":2}), json!({"n":11})]);
    assert!(e.ingestion_partition_source("p", "d", "dst").is_ok());
}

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
