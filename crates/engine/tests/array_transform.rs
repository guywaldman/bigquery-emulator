use bq_engine::Engine;
use serde_json::json;

#[test]
fn filter_and_transform_arrays() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ARRAY_FILTER([1,2,NULL], x -> x > 1) AS a, ARRAY_TRANSFORM([1,2,NULL], x -> x > 1) AS b", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":[2],"b":[false,true,null]})]);
}
