use bq_engine::Engine;
use serde_json::json;

#[test]
fn lax_numeric_conversions() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT LAX_INT32(JSON '1.5') AS a, LAX_UINT32(JSON '-1') AS b, LAX_FLOAT(JSON 'true') AS c, LAX_INT32_ARRAY(JSON '[1.5, null, true]') AS d", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":2,"b":null,"c":null,"d":[2,null,1]})]
    );
    let result = engine.query("p", "SELECT LAX_UINT64(JSON '-0.1') AS a, LAX_FLOAT(JSON '1e100') AS b, LAX_INT64_ARRAY(JSON '[1.5, true]') AS c", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":0,"b":null,"c":[2,1]})]);
}
