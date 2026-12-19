use bq_engine::Engine;
use serde_json::json;

#[test]
fn null_map_entry_has_a_specific_error() {
    let e = Engine::open(None).unwrap();
    let error = e.query("p", "SELECT MAP_FROM_ARRAY([STRUCT('a' AS k, 1 AS v), CAST(NULL AS STRUCT<k STRING, v INT64>)])", &json!({})).err().unwrap();
    assert_eq!(error.to_string(), "MAP_FROM_ARRAY element is NULL");
    assert!(
        e.query(
            "p",
            "SELECT MAP_GET(MAP_FROM_ARRAY([STRUCT(NULL AS k, 1 AS v)]), NULL) AS v",
            &json!({})
        )
        .is_ok()
    );
}
