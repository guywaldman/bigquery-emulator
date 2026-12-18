use bq_engine::Engine;
use serde_json::json;

#[test]
fn additive_schema_updates_preserve_rows_and_metadata() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let initial = json!({"fields":[{"name":"id","type":"INTEGER","description":"original"},{"name":"info","type":"RECORD","fields":[{"name":"label","type":"STRING"}]}]});
    engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"description":"kept","labels":{"team":"data"},"schema":initial})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"id":1,"info":{"label":"a"}})])
        .unwrap();
    let updated = json!({"fields":[{"name":"id","type":"INTEGER","description":"original"},{"name":"info","type":"RECORD","fields":[{"name":"label","type":"STRING"},{"name":"amount","type":"INTEGER"}]},{"name":"extra","type":"STRING"}]});
    let result = engine
        .update_table("p", "d", "t", json!({"schema":updated}), false)
        .unwrap();
    assert_eq!(result["description"], "kept");
    assert_eq!(result["labels"]["team"], "data");
    assert_eq!(result["schema"]["fields"][0]["description"], "original");
    assert_eq!(result["schema"]["fields"][1]["fields"][1]["name"], "amount");
    let rows = engine
        .query(
            "p",
            "SELECT id, info.label AS label, info.amount AS amount, extra FROM `p.d.t`",
            &json!({}),
        )
        .unwrap()
        .rows;
    assert_eq!(
        rows,
        vec![json!({"id":1,"label":"a","amount":null,"extra":null})]
    );
    engine
        .query(
            "p",
            "ALTER TABLE `p.d.t` ADD COLUMN new_value BIGINT",
            &json!({}),
        )
        .unwrap();
    let table = engine.get_table("p", "d", "t").unwrap();
    assert_eq!(table["description"], "kept");
    assert_eq!(table["schema"]["fields"][3]["name"], "new_value");
}

#[test]
fn repeated_records_and_rejected_changes_remain_consistent() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let old = json!({"fields":[{"name":"items","type":"RECORD","mode":"REPEATED","fields":[{"name":"n","type":"INTEGER"}]}]});
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"t"},"schema":old}),
        )
        .unwrap();
    engine
        .insert("p", "d", "t", &[json!({"items":[{"n":1}]})])
        .unwrap();
    let added = json!({"fields":[{"name":"items","type":"RECORD","mode":"REPEATED","fields":[{"name":"n","type":"INTEGER"},{"name":"note","type":"STRING"}]},{"name":"tags","type":"STRING","mode":"REPEATED"}]});
    engine
        .update_table("p", "d", "t", json!({"schema":added}), false)
        .unwrap();
    let result = engine
        .query("p", "SELECT items, tags FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"items":[{"n":1,"note":null}],"tags":[]})]
    );
    let invalid = json!({"fields":[{"name":"items","type":"RECORD","mode":"REPEATED","fields":[{"name":"n","type":"INTEGER"},{"name":"note","type":"STRING"},{"name":"bad","type":"STRING","mode":"REPEATED"}]},{"name":"tags","type":"STRING","mode":"REPEATED"}]});
    assert!(
        engine
            .update_table("p", "d", "t", json!({"schema":invalid}), false)
            .is_err()
    );
    assert_eq!(
        engine
            .query("p", "SELECT items, tags FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        result.rows
    );
}
