use bq_engine::Engine;
use serde_json::json;

#[test]
fn includes_nulls_and_lambdas() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ARRAY_INCLUDES([NULL,1], 1) AS a, ARRAY_INCLUDES([NULL], 1) AS b, ARRAY_INCLUDES([NULL,1], e -> e IS NULL) AS c, ARRAY_INCLUDES_ALL([NULL,1], [NULL,1]) AS d, ARRAY_INCLUDES_ANY([NULL,1], [NULL,1]) AS e", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":true,"b":false,"c":true,"d":false,"e":true})]
    );
}
