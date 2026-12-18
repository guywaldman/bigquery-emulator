use bq_engine::Engine;
use serde_json::json;

#[test]
fn boolean_json_is_not_a_float() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT LAX_FLOAT64(JSON 'true') AS t, LAX_FLOAT64(JSON 'false') AS f, LAX_FLOAT64(JSON '1') AS n, LAX_FLOAT64(JSON '\"2.5\"') AS s", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"t":null,"f":null,"n":1.0,"s":2.5})]);
    for field in r.schema["fields"].as_array().unwrap() {
        assert_eq!(field["type"], "FLOAT");
    }
}
