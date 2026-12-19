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

#[cfg(feature = "collation")]
#[test]
fn includes_respects_array_and_target_collation() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ARRAY_INCLUDES([COLLATE('A','und:ci')], 'a') AS a, ARRAY_INCLUDES(['A'], COLLATE('a','und:ci')) AS b, ARRAY_INCLUDES_ANY(['x','A'], [COLLATE('a','und:ci'), NULL]) AS c, ARRAY_INCLUDES_ALL([COLLATE('A','und:ci'), 'b'], ['a','B']) AS d, ARRAY_INCLUDES([COLLATE('A','und:ci')], x -> x = 'a') AS e", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":true,"b":true,"c":true,"d":true,"e":true})]
    );
}
