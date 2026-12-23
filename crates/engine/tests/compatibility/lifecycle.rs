use bq_engine::Engine;
use serde_json::json;

#[test]
fn missing_and_null_repeated_fields_are_empty() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[
        {"name":"id","type":"INTEGER"},
        {"name":"tags","type":"STRING","mode":"REPEATED"},
        {"name":"info","type":"RECORD","fields":[{"name":"nested","type":"INTEGER","mode":"REPEATED"}]}
    ]}})).unwrap();
    engine
        .insert(
            "p",
            "d",
            "t",
            &[
                json!({"id":1,"info":{}}),
                json!({"id":2,"tags":null,"info":{"nested":null}}),
            ],
        )
        .unwrap();
    assert!(
        engine
            .insert(
                "p",
                "d",
                "t",
                &[json!({"id":3,"tags":["valid"]}), json!({"id":4,"tags":7})]
            )
            .is_err()
    );
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
        2
    );
    let result = engine
        .query("p", "SELECT * FROM `p.d.t` ORDER BY id", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"id":1,"tags":[],"info":{"nested":[]}}),
            json!({"id":2,"tags":[],"info":{"nested":[]}})
        ]
    );
}

#[test]
fn persistent_namespaces_views_routines_and_metadata() {
    let path = std::env::temp_dir().join(format!(
        "bq-lifecycle-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let engine = Engine::open(Some(&path)).unwrap();
        for d in ["a", "b"] {
            engine
                .create_dataset(
                    "p",
                    json!({"datasetReference":{"datasetId":d},"labels":{"initial":"yes"}}),
                )
                .unwrap();
            engine.create_table("p",d,json!({"tableReference":{"tableId":"items"},"schema":{"fields":[{"name":"id","type":"INTEGER"}]}})).unwrap();
        }
        assert_eq!(
            engine
                .query("p", "SELECT COUNT(*) AS n FROM `p.a.items`", &json!({}))
                .unwrap()
                .rows[0]["n"],
            0
        );
        engine
            .insert("p", "a", "items", &[json!({"id":1})])
            .unwrap();
        engine
            .insert("p", "b", "items", &[json!({"id":2})])
            .unwrap();
        engine
            .update_dataset("p", "a", json!({"labels":{"team":"analysis"}}), false)
            .unwrap();
        engine
            .query(
                "p",
                "CREATE VIEW `p.a.v` AS SELECT id FROM `p.a.items`",
                &json!({}),
            )
            .unwrap();
        engine.create_routine("p","a",json!({"routineReference":{"routineId":"twice"},"routineType":"SCALAR_FUNCTION","arguments":[{"name":"x"}],"definitionBody":"x * 2"})).unwrap();
        engine
            .query(
                "p",
                "CREATE SEARCH INDEX ix ON `p.a.items` (id)",
                &json!({}),
            )
            .unwrap();
        engine
            .query(
                "p",
                "CREATE SEARCH INDEX ix ON `p.b.items` (id)",
                &json!({}),
            )
            .unwrap();
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        assert_eq!(
            engine.get_dataset("p", "a").unwrap()["labels"],
            json!({"initial":"yes","team":"analysis"})
        );
        assert_eq!(
            engine.read_table("p", "a", "items", 0, 10).unwrap().rows,
            vec![json!({"id":1})]
        );
        assert_eq!(
            engine.read_table("p", "b", "items", 0, 10).unwrap().rows,
            vec![json!({"id":2})]
        );
        assert_eq!(
            engine
                .query("p", "SELECT `p.a.twice`(3) AS n", &json!({}))
                .unwrap()
                .rows[0]["n"],
            6
        );
        assert_eq!(engine.get_table("p", "a", "v").unwrap()["type"], "VIEW");
        engine.delete_table("p", "a", "v").unwrap();
        assert!(engine.get_table("p", "a", "v").is_err());
        engine
            .query("p", "DROP SEARCH INDEX ix ON `p.a.items`", &json!({}))
            .unwrap();
        let indexes = engine
            .query(
                "p",
                "SELECT table_name FROM `p.b.INFORMATION_SCHEMA.INDEXES`",
                &json!({}),
            )
            .unwrap();
        assert_eq!(indexes.rows, vec![json!({"table_name":"items"})]);
    }
    std::fs::remove_file(path).unwrap();
}
