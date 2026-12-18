use bq_engine::Engine;
use serde_json::json;

#[test]
fn search_index_survives_reopen_and_drops() {
    let path = std::env::temp_dir().join(format!(
        "bq-index-{}-{}.db",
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
        engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"id","type":"INTEGER"}]}})).unwrap();
        engine.insert("p", "d", "t", &[json!({"id":42})]).unwrap();
        engine
            .query("p", "CREATE SEARCH INDEX ix ON `p.d.t` (id)", &json!({}))
            .unwrap();
        assert!(
            engine
                .query(
                    "p",
                    "CREATE SEARCH INDEX bad ON `p.d.t` (ALL COLUMNS)",
                    &json!({})
                )
                .is_err()
        );
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .query(
                "p",
                "CREATE SEARCH INDEX IF NOT EXISTS ix ON `p.d.t` (id)",
                &json!({}),
            )
            .unwrap();
        engine
            .query("p", "CREATE TABLE `p.d.other` (id INT64)", &json!({}))
            .unwrap();
        engine
            .query(
                "p",
                "CREATE SEARCH INDEX ix ON `p.d.other` (id)",
                &json!({}),
            )
            .unwrap();
        engine
            .query("p", "DROP SEARCH INDEX ix ON `p.d.other`", &json!({}))
            .unwrap();
        engine
            .query(
                "p",
                "DROP SEARCH INDEX IF EXISTS ix ON `p.d.other`",
                &json!({}),
            )
            .unwrap();
        let indexes=engine.query("p","SELECT table_name, index_name, index_type, index_status FROM `p.d.INFORMATION_SCHEMA.INDEXES`",&json!({})).unwrap();
        assert_eq!(
            indexes.rows,
            vec![
                json!({"table_name":"t","index_name":"ix","index_type":"SEARCH","index_status":"ACTIVE"})
            ]
        );
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"other"}}))
            .unwrap();
        assert!(
            engine
                .query(
                    "p",
                    "SELECT index_name FROM `p.other.INFORMATION_SCHEMA.INDEXES`",
                    &json!({})
                )
                .unwrap()
                .rows
                .is_empty()
        );
        assert_eq!(
            engine
                .query("p", "SELECT id FROM `p.d.t` WHERE id = 42", &json!({}))
                .unwrap()
                .rows,
            vec![json!({"id":42})]
        );
        engine
            .query("p", "DROP SEARCH INDEX ix ON `p.d.t`", &json!({}))
            .unwrap();
        assert!(
            engine
                .query(
                    "p",
                    "SELECT index_name FROM `p.d.INFORMATION_SCHEMA.INDEXES`",
                    &json!({})
                )
                .unwrap()
                .rows
                .is_empty()
        );
    }
    std::fs::remove_file(path).unwrap();
}
