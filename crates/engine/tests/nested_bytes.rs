use bq_engine::Engine;
use serde_json::json;

#[test]
fn nested_bytes_round_trip() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"records","type":"RECORD","mode":"REPEATED","fields":[{"name":"value","type":"BYTES"}]}]}})).unwrap();
    engine
        .insert(
            "p",
            "d",
            "t",
            &[json!({"records":[{"value":"iVBORw=="},{"value":"AAEC/w=="}]})],
        )
        .unwrap();
    let result = engine.query("p", "SELECT * FROM d.t", &json!({})).unwrap();
    assert_eq!(result.rows[0]["records"][0]["value"], "iVBORw==");
    assert_eq!(result.rows[0]["records"][1]["value"], "AAEC/w==");
}
