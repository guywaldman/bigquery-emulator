use bq_engine::Engine;
use serde_json::json;

#[test]
fn information_schema_is_scoped_and_includes_views() {
    let engine = Engine::open(None).unwrap();
    for dataset in ["d", "other"] {
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":dataset}}))
            .unwrap();
    }
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"items"}, "schema":{"fields":[{"name":"id","type":"INTEGER","mode":"REQUIRED"},{"name":"name","type":"STRING"}]}})).unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"v"}, "view":{"query":"SELECT id FROM `p.d.items`"}})).unwrap();
    engine.create_table("p", "other", json!({"tableReference":{"tableId":"secret"}, "schema":{"fields":[{"name":"id","type":"INTEGER"}]}})).unwrap();
    let result = engine.query("p", "SELECT table_name, table_type FROM `p.d.INFORMATION_SCHEMA.TABLES` ORDER BY table_name", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"table_name":"items","table_type":"BASE TABLE"}),
            json!({"table_name":"v","table_type":"VIEW"})
        ]
    );
    let result = engine.query("p", "SELECT column_name, data_type, is_nullable FROM d.INFORMATION_SCHEMA.COLUMNS WHERE table_name = 'items' ORDER BY ordinal_position", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"column_name":"id","data_type":"INT64","is_nullable":"NO"}),
            json!({"column_name":"name","data_type":"STRING","is_nullable":"YES"})
        ]
    );
    let result = engine
        .query(
            "p",
            "SELECT catalog_name, schema_name FROM `d.INFORMATION_SCHEMA.SCHEMATA`",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"catalog_name":"p","schema_name":"d"})]
    );
}

#[test]
fn sql_created_table_schema_retains_nested_types() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.query("p", "CREATE TABLE `p.d.original` AS SELECT [1, 2] AS numbers, {'label': 'x', 'value': 7} AS record", &json!({})).unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE `p.d.copy` AS SELECT * FROM `p.d.original`",
            &json!({}),
        )
        .unwrap();
    let table = engine.get_table("p", "d", "copy").unwrap();
    let fields = table["schema"]["fields"].as_array().unwrap();
    assert_eq!(fields[0]["mode"], "REPEATED");
    assert_eq!(fields[0]["type"], "INTEGER");
    assert_eq!(fields[1]["type"], "RECORD");
    assert_eq!(fields[1]["fields"][0]["name"], "label");
}

#[test]
fn region_schemata_and_quoted_dataset_prefix() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset(
            "p",
            json!({"datasetReference":{"datasetId":"us_data"},"location":"US"}),
        )
        .unwrap();
    engine
        .create_dataset(
            "p",
            json!({"datasetReference":{"datasetId":"eu_data"},"location":"EU"}),
        )
        .unwrap();
    engine
        .create_dataset(
            "other",
            json!({"datasetReference":{"datasetId":"foreign"},"location":"US"}),
        )
        .unwrap();
    engine.create_table("p", "us_data", json!({"tableReference":{"tableId":"items"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    let schema = engine.query("p", "SELECT schema_name FROM `p.region-us.INFORMATION_SCHEMA.SCHEMATA` ORDER BY schema_name", &json!({})).unwrap();
    assert_eq!(schema.rows, vec![json!({"schema_name":"us_data"})]);
    let schema = engine
        .query(
            "p",
            "SELECT schema_name FROM `region-eu.INFORMATION_SCHEMA.SCHEMATA`",
            &json!({}),
        )
        .unwrap();
    assert_eq!(schema.rows, vec![json!({"schema_name":"eu_data"})]);
    let tables = engine
        .query(
            "p",
            "SELECT table_name FROM `p.us_data`.INFORMATION_SCHEMA.TABLES",
            &json!({}),
        )
        .unwrap();
    assert_eq!(tables.rows, vec![json!({"table_name":"items"})]);
}

#[test]
fn ddl_replacement_does_not_inherit_stale_metadata() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let resource = json!({"tableReference":{"tableId":"t"},"description":"old description","schema":{"fields":[{"name":"id","type":"INTEGER","description":"old field"}]}});
    engine.create_table("p", "d", resource.clone()).unwrap();
    engine
        .query(
            "p",
            "CREATE OR REPLACE TABLE `p.d.t` (id VARCHAR)",
            &json!({}),
        )
        .unwrap();
    let replaced = engine.get_table("p", "d", "t").unwrap();
    assert!(replaced["description"].is_null());
    assert_eq!(replaced["schema"]["fields"][0]["type"], "STRING");
    assert!(replaced["schema"]["fields"][0]["description"].is_null());
    engine.delete_table("p", "d", "t").unwrap();
    let created = engine.create_table("p", "d", resource).unwrap();
    assert_eq!(created["description"], "old description");
    engine.query("p", "DROP TABLE `p.d.t`", &json!({})).unwrap();
    let new = json!({"tableReference":{"tableId":"t"},"description":"new description","schema":{"fields":[{"name":"new_id","type":"INTEGER"}]}});
    engine.create_table("p", "d", new).unwrap();
    assert_eq!(
        engine.get_table("p", "d", "t").unwrap()["description"],
        "new description"
    );
    engine
        .query(
            "p",
            "ALTER TABLE `p.d.t` ALTER COLUMN new_id TYPE VARCHAR",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        engine.get_table("p", "d", "t").unwrap()["schema"]["fields"][0]["type"],
        "STRING"
    );
}

#[test]
fn table_metadata_survives_reopen_and_view_update() {
    let path = std::env::temp_dir().join(format!(
        "bq-catalog-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"v"},"description":"owner's view metadata","view":{"query":"SELECT 1 AS n"}})).unwrap();
        engine
            .update_table(
                "p",
                "d",
                "v",
                json!({"view":{"query":"SELECT 2 AS n"}}),
                false,
            )
            .unwrap();
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        let view = engine.get_table("p", "d", "v").unwrap();
        assert_eq!(view["description"], "owner's view metadata");
        assert_eq!(view["view"]["query"], "SELECT 2 AS n");
        assert!(view.get("__bq_marker").is_none());
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn iam_policy_survives_reopen_and_resource_updates() {
    let path = std::env::temp_dir().join(format!(
        "bq-policy-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let policy;
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_routine("p","d",json!({"routineReference":{"routineId":"r"},"routineType":"SCALAR_FUNCTION","definitionBody":"1"})).unwrap();
        policy = engine
            .iam_policy(
                "p",
                "d",
                "r",
                true,
                Some(
                    json!({"bindings":[{"role":"roles/viewer","members":["user:a@example.com"]}]}),
                ),
            )
            .unwrap();
        engine
            .update_routine(
                "p",
                "d",
                "r",
                json!({"routineType":"SCALAR_FUNCTION","definitionBody":"2"}),
            )
            .unwrap();
        assert!(
            engine.list_routines("p", "d").unwrap()[0]
                .get("__iam")
                .is_none()
        );
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        assert_eq!(
            engine.iam_policy("p", "d", "r", true, None).unwrap(),
            policy
        );
        engine.delete_routine("p", "d", "r").unwrap();
        assert!(engine.iam_policy("p", "d", "r", true, None).is_err());
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn case_insensitive_dataset_resolves_table_names() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset(
            "p",
            json!({"datasetReference":{"datasetId":"ci"},"isCaseInsensitive":true}),
        )
        .unwrap();
    engine.create_table("p", "ci", json!({"tableReference":{"tableId":"MyTable"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    assert_eq!(
        engine.get_table("p", "ci", "mytable").unwrap()["tableReference"]["tableId"],
        "MyTable"
    );
    engine
        .update_table(
            "p",
            "ci",
            "MYTABLE",
            json!({"description":"updated"}),
            false,
        )
        .unwrap();
    assert_eq!(
        engine.get_table("p", "ci", "MyTable").unwrap()["description"],
        "updated"
    );
    engine.delete_table("p", "ci", "myTABLE").unwrap();
    assert!(engine.get_table("p", "ci", "MyTable").is_err());
}

#[test]
fn empty_schema_table_can_be_listed_updated_and_deleted() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"empty"}}))
        .unwrap();
    assert_eq!(
        e.get_table("p", "d", "empty").unwrap()["schema"]["fields"],
        json!([])
    );
    assert_eq!(e.table_row_count("p", "d", "empty").unwrap(), 0);
    assert!(
        e.read_table("p", "d", "empty", 0, 10)
            .unwrap()
            .rows
            .is_empty()
    );
    assert_eq!(e.list_tables("p", "d").unwrap().len(), 1);
    assert!(e.delete_dataset("p", "d", false).is_err());
    assert!(
        e.update_table(
            "p",
            "d",
            "empty",
            json!({"schema":{"fields":[{"name":"bad","type":"NO_SUCH_TYPE"}]}}),
            false
        )
        .is_err()
    );
    assert_eq!(
        e.get_table("p", "d", "empty").unwrap()["schema"]["fields"],
        json!([])
    );
    e.update_table(
        "p",
        "d",
        "empty",
        json!({"schema":{"fields":[{"name":"n","type":"INTEGER"}]}}),
        false,
    )
    .unwrap();
    e.insert("p", "d", "empty", &[json!({"n":1})]).unwrap();
    assert_eq!(e.table_row_count("p", "d", "empty").unwrap(), 1);
    e.delete_table("p", "d", "empty").unwrap();
    assert!(e.list_tables("p", "d").unwrap().is_empty());
}

#[test]
fn empty_schema_table_materializes_on_first_load_and_cannot_be_shadowed() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table(
        "p",
        "d",
        json!({"tableReference":{"tableId":"empty"},"description":"kept"}),
    )
    .unwrap();
    assert!(
        e.query("p", "DROP TABLE `p.d.empty` unexpected", &json!({}))
            .is_err()
    );
    assert!(
        e.query("p", "DROP TABLE `p.d.empty`; SELECT FROM", &json!({}))
            .is_err()
    );
    assert!(e.get_table("p", "d", "empty").is_ok());
    e.create_table("p", "d", json!({"tableReference":{"tableId":"drop_empty"}}))
        .unwrap();
    let result = e
        .query(
            "p",
            "DROP TABLE `p.d.drop_empty`; SELECT 1 AS n",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"n":1})]);
    assert!(e.get_table("p", "d", "drop_empty").is_err());
    assert!(
        e.query("p", "CREATE TABLE `p.d.empty` AS SELECT 1 AS n", &json!({}))
            .is_err()
    );
    assert!(
        e.query(
            "p",
            "CREATE TABLE IF NOT EXISTS `p.d.empty` AS SELECT 1 AS n",
            &json!({})
        )
        .is_ok()
    );
    assert!(
        e.get_table("p", "d", "empty").unwrap()["schema"]["fields"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    assert!(
        e.write_job_rows(
            "p",
            "d",
            "empty",
            &schema,
            &[json!({"n":"bad"})],
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.get_table("p", "d", "empty").unwrap()["schema"]["fields"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    e.write_job_rows("p", "d", "empty", &schema, &[json!({"n":7})], &json!({}))
        .unwrap();
    assert_eq!(
        e.get_table("p", "d", "empty").unwrap()["description"],
        "kept"
    );
    assert_eq!(e.table_row_count("p", "d", "empty").unwrap(), 1);
}
#[test]
fn concurrent_sql_and_schema_less_creation_cannot_shadow() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset(
            "p",
            serde_json::json!({"datasetReference":{"datasetId":"d"}}),
        )
        .unwrap();
    for index in 0..32 {
        let name = format!("t{index}");
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let name = &name;
            let barrier = &barrier;
            let engine = &engine;
            let api = scope.spawn(move || {
                barrier.wait();
                engine
                    .create_table(
                        "p",
                        "d",
                        serde_json::json!({"tableReference":{"tableId":name}}),
                    )
                    .is_ok()
            });
            let sql = scope.spawn(move || {
                barrier.wait();
                engine
                    .query(
                        "p",
                        &format!("CREATE TABLE `p.d.{name}` (x INT64)"),
                        &serde_json::json!({}),
                    )
                    .is_ok()
            });
            assert_ne!(api.join().unwrap(), sql.join().unwrap());
        });
        assert_eq!(
            engine
                .list_tables("p", "d")
                .unwrap()
                .iter()
                .filter(|t| t["tableReference"]["tableId"] == name)
                .count(),
            1
        );
    }
}

#[test]
fn external_metadata_is_persistent_and_reads_fail_closed() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset(
            "p",
            serde_json::json!({"datasetReference":{"datasetId":"d"}}),
        )
        .unwrap();
    let table = serde_json::json!({"tableReference":{"tableId":"external"},"externalDataConfiguration":{"sourceFormat":"AVRO","sourceUris":["gs://b/input"]},"schema":{"fields":[{"name":"x","type":"STRING"}]}});
    engine.create_table("p", "d", table).unwrap();
    assert_eq!(
        engine.get_table("p", "d", "external").unwrap()["type"],
        "EXTERNAL"
    );
    assert_eq!(engine.list_tables("p", "d").unwrap()[0]["type"], "EXTERNAL");
    assert!(engine.read_table("p", "d", "external", 0, 10).is_err());
    assert!(
        engine
            .query("p", "SELECT * FROM `p.d.external`", &serde_json::json!({}))
            .is_err()
    );
    assert!(engine.table_row_count("p", "d", "external").is_err());
    engine.update_table("p", "d", "external", serde_json::json!({"schema":{"fields":[{"name":"x","type":"STRING"},{"name":"y","type":"INTEGER"}]}}), false).unwrap();
    assert_eq!(
        engine.get_table("p", "d", "external").unwrap()["schema"]["fields"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(engine.read_table("p", "d", "external", 0, 10).is_err());
    engine.delete_table("p", "d", "external").unwrap();
}
