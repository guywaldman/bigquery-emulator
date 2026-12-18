use bq_engine::Engine;
use serde_json::json;

#[test]
fn extract_bigquery_golden_sketches() {
    let engine = Engine::open(None).unwrap();
    let i = "CHEQCiAEigcYCBoQChoBASIBCioMEgoBAQEBAQEBAQEB";
    let f = "CHEQAiAKigcsCBoQChoIAAAAAADwWMAiCAAAAAAA0FjAKhIKEAAAAAAA8FjAAAAAAADQWMA=";
    let sql = format!(
        "SELECT KLL_QUANTILES.EXTRACT_INT64(FROM_BASE64('{i}'), 4) AS a, kll_quantiles . extract_point_int64(FROM_BASE64('{i}'), 0.5) AS b, KLL_QUANTILES.EXTRACT_FLOAT64(FROM_BASE64('{f}'), 2) AS c, KLL_QUANTILES.EXTRACT_POINT_FLOAT64(FROM_BASE64('{f}'), 1.0) AS d"
    );
    let result = engine.query("p", &sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":[1,3,5,8,10],"b":5,"c":[-99.75,-99.75,-99.25],"d":-99.25})]
    );
    let fields = result.schema["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["INTEGER", "INTEGER", "FLOAT", "FLOAT"]
    );
    assert_eq!(fields[0]["mode"], "REPEATED");
    assert_eq!(fields[2]["mode"], "REPEATED");
    for sql in [
        format!("SELECT KLL_QUANTILES.EXTRACT_FLOAT64(FROM_BASE64('{i}'), 2)"),
        format!("SELECT KLL_QUANTILES.EXTRACT_INT64(FROM_BASE64('{i}'), 0)"),
        format!("SELECT KLL_QUANTILES.EXTRACT_INT64(FROM_BASE64('{i}'), 100001)"),
        format!(
            "SELECT KLL_QUANTILES.EXTRACT_POINT_INT64(FROM_BASE64('{i}'), CAST('NaN' AS FLOAT64))"
        ),
        format!("SELECT KLL_QUANTILES.EXTRACT_POINT_INT64(FROM_BASE64('{i}'), 1.1)"),
        "SELECT KLL_QUANTILES.EXTRACT_INT64(b'bad', 2)".to_owned(),
    ] {
        assert!(engine.query("p", &sql, &json!({})).is_err(), "{sql}");
    }
    let nulls = engine.query("p", "SELECT KLL_QUANTILES.EXTRACT_POINT_INT64(CAST(NULL AS BYTES), 0.5) IS NULL AS a, KLL_QUANTILES.EXTRACT_FLOAT64(CAST(NULL AS BYTES), 2) IS NULL AS b", &json!({})).unwrap();
    assert_eq!(nulls.rows, vec![json!({"a":true,"b":true})]);
    assert_eq!(
        engine
            .query("p", "SELECT 42 AS v", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":42})]
    );
}

#[test]
fn malformed_sketch_mutations_do_not_panic() {
    use base64::Engine as _;
    let original = base64::engine::general_purpose::STANDARD
        .decode("CHEQCiAEigcYCBoQChoBASIBCioMEgoBAQEBAQEBAQEB")
        .unwrap();
    for i in 0..original.len() {
        for value in [0, 127, 128, 255] {
            let mut bytes = original.clone();
            bytes[i] = value;
            assert!(
                std::panic::catch_unwind(|| {
                    if let Ok(sketch) = zetasketch::kll::KllSketch::from_bytes(&bytes) {
                        let _ = sketch.quantiles(4);
                        let _ = sketch.point(0.5);
                    }
                })
                .is_ok()
            );
        }
    }
}
