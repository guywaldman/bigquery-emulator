use bq_engine::Engine;
use serde_json::json;

#[test]
fn array_lambdas_receive_zero_based_offsets() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ARRAY_TRANSFORM([10,10,10], (e,i)->e+i) a, ARRAY_FILTER([1,2,3], (e,i)->e>i) b, ARRAY_TRANSFORM([10,10,10], (e,i)->e+i)[OFFSET(1)] c, ARRAY_FILTER([1,2,3], (e,i)->i=1) d", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":[10,11,12],"b":[1,2,3],"c":11,"d":[2]})]
    );
}

#[test]
fn indexed_lambdas_handle_nulls_and_shadow_outer_names() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ARRAY_TRANSFORM([1,2], (x,i)->x+i) a, ARRAY_FILTER([1,NULL,3], (x,i)->x>i) b, ARRAY_TRANSFORM(CAST(NULL AS ARRAY<INT64>), (x,i)->x+i) c, ARRAY_FILTER(ARRAY<INT64>[], (x,i)->x>i) d FROM (SELECT 99 x, 99 i)", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":[1,3],"b":[1,3],"c":null,"d":[]})]
    );
}
