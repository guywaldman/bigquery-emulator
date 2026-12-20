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

#[test]
fn mixed_nested_values_and_empty_repeated_fields() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"mixed"},"schema":{"fields":[
        {"name":"records","type":"RECORD","mode":"REPEATED","fields":[
            {"name":"value","type":"BYTES"}, {"name":"ts","type":"TIMESTAMP"},
            {"name":"amount","type":"BIGNUMERIC"}, {"name":"items","type":"INTEGER","mode":"REPEATED"}
        ]}
    ]}})).unwrap();
    engine.insert("p", "d", "mixed", &[
        json!({"records":[{"value":"AAEC/w==", "ts":"2024-01-01T00:00:00Z", "amount":"1.25"}]}),
        json!({}),
    ]).unwrap();
    let result = engine
        .query("p", "SELECT * FROM d.mixed", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["records"][0]["value"], "AAEC/w==");
    assert_eq!(result.rows[0]["records"][0]["items"], json!([]));
    assert_eq!(result.rows[1]["records"], json!([]));
    let times = engine.query("p", "SELECT UNIX_MICROS(records[OFFSET(0)].ts) AS ts FROM d.mixed WHERE ARRAY_LENGTH(records) > 0", &json!({})).unwrap();
    assert_eq!(times.rows[0]["ts"], 1704067200000000_i64);
}
