use bq_engine::Engine;
use serde_json::json;

#[test]
fn extract_bigquery_golden_sketches_and_null() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT HLL_COUNT.EXTRACT(FROM_BASE64('CHAQARgCIAiCBwsQARgKIA8yA52FAQ==')) AS a, hll_count . extract(FROM_BASE64('CHAQAhgCIAiCBw0QAhgKIA8yBZ2FAe8z')) AS b, HLL_COUNT.EXTRACT(CAST(NULL AS BYTES)) AS n";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":1,"b":2,"n":0})]);
    assert!(
        result.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "INTEGER")
    );
    assert!(
        engine
            .query("p", "SELECT HLL_COUNT.EXTRACT(b'bad')", &json!({}))
            .is_err()
    );
    assert_eq!(
        engine
            .query("p", "SELECT 42 AS v", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":42})]
    );
}

#[test]
fn malformed_sketches_do_not_panic() {
    let mut state = 0x5eed_u64;
    for size in 0..256 {
        let mut bytes = vec![0; size];
        for byte in &mut bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state as u8;
        }
        assert!(
            std::panic::catch_unwind(|| {
                if let Ok(mut sketch) = zetasketch::HyperLogLogPlusPlus::from_bytes(&bytes) {
                    let _ = sketch.estimate();
                }
            })
            .is_ok()
        );
    }
}
