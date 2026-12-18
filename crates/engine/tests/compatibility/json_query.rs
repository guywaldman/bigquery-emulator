use bq_engine::Engine;
use serde_json::json;

#[test]
fn json_logical_type_survives_query_projection() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"j","type":"JSON"},{"name":"s","type":"STRING"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"j":"{\"n\":1}","s":"text"})])
        .unwrap();
    let result = engine
        .query(
            "p",
            "SELECT j AS renamed, s, JSON '{\"x\":2}' AS literal FROM `p.d.t`",
            &json!({}),
        )
        .unwrap();
    let fields = result.schema["fields"].as_array().unwrap();
    assert_eq!(fields[0]["type"], "JSON");
    assert_eq!(fields[1]["type"], "STRING");
    assert_eq!(fields[2]["type"], "JSON");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(result.rows[0]["renamed"].as_str().unwrap())
            .unwrap(),
        json!({"n":1})
    );
}
