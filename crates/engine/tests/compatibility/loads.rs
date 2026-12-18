use bq_engine::Engine;
use serde_json::json;

#[test]
fn load_is_atomic_without_staging_tables() {
    let path = std::env::temp_dir().join(format!(
        "bq-load-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let schema = json!({"fields":[{"name":"id","type":"INTEGER","mode":"REQUIRED"}]});
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        for name in ["_bq_stage_0", "_bq_load_stage"] {
            engine
                .create_table(
                    "p",
                    "d",
                    json!({"tableReference":{"tableId":name},"schema":schema}),
                )
                .unwrap();
            engine.insert("p", "d", name, &[json!({"id":99})]).unwrap();
        }
        engine
            .write_job_rows("p", "d", "dest", &schema, &[json!({"id":1})], &json!({}))
            .unwrap();
        assert!(
            engine
                .write_job_rows(
                    "p",
                    "d",
                    "new_destination",
                    &schema,
                    &[json!({"id":null})],
                    &json!({})
                )
                .is_err()
        );
        assert!(engine.get_table("p", "d", "new_destination").is_err());
        let mut rows: Vec<_> = (0..2500).map(|id| json!({"id":id})).collect();
        rows.push(json!({"id":null}));
        assert!(
            engine
                .write_job_rows(
                    "p",
                    "d",
                    "dest",
                    &schema,
                    &rows,
                    &json!({"writeDisposition":"WRITE_TRUNCATE"})
                )
                .is_err()
        );

        assert!(
            engine
                .write_job_rows(
                    "p",
                    "d",
                    "dest",
                    &schema,
                    &[json!({"id":2}), json!({"id":null})],
                    &json!({"writeDisposition":"WRITE_TRUNCATE"})
                )
                .is_err()
        );
        assert_eq!(
            engine.read_table("p", "d", "dest", 0, 10).unwrap().rows,
            vec![json!({"id":1})]
        );
        engine
            .write_job_rows(
                "p",
                "d",
                "dest",
                &schema,
                &[json!({"id":2})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap();

        assert_eq!(
            engine
                .read_table("p", "d", "_bq_load_stage", 0, 10)
                .unwrap()
                .rows,
            vec![json!({"id":99})]
        );
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .write_job_rows(
                "p",
                "d",
                "dest",
                &schema,
                &[json!({"id":3})],
                &json!({"writeDisposition":"WRITE_APPEND"}),
            )
            .unwrap();
        assert_eq!(
            engine
                .read_table("p", "d", "_bq_stage_0", 0, 10)
                .unwrap()
                .rows,
            vec![json!({"id":99})]
        );
        assert_eq!(
            engine.read_table("p", "d", "dest", 0, 10).unwrap().rows,
            vec![json!({"id":1}), json!({"id":2}), json!({"id":3})]
        );
        assert_eq!(engine.list_tables("p", "d").unwrap().len(), 3);
    }
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "geo")]
#[test]
fn newly_loaded_table_keeps_declared_schema() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"tags","type":"STRING","mode":"REPEATED"},{"name":"data","type":"JSON"},{"name":"point","type":"GEOGRAPHY"}]});
    engine
        .write_job_rows(
            "p",
            "d",
            "dest",
            &schema,
            &[json!({"tags":["a"],"data":"{\"x\":1}","point":"POINT (1 2)"})],
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        engine.get_table("p", "d", "dest").unwrap()["schema"],
        schema
    );
    assert_eq!(
        engine
            .read_table("p", "d", "dest", 0, 10)
            .unwrap()
            .total_rows,
        1
    );
}
