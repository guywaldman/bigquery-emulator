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

#[test]
fn local_kll_weighted_merge_and_type_checks() {
    let engine = Engine::open(None).unwrap();
    let sql = "WITH s AS (SELECT KLL_QUANTILES.INIT_INT64(t.x, 1000, weight => t.w) AS sketch FROM UNNEST([STRUCT(1 AS x, 3 AS w), STRUCT(9 AS x, 1 AS w)]) t) SELECT KLL_QUANTILES.EXTRACT_INT64(sketch, 2) AS q, KLL_QUANTILES.EXTRACT_POINT_INT64(sketch, 1.0) AS max FROM s";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"q":[1,1,9],"max":9})]);
    let result = engine.query("p", "WITH s AS (SELECT KLL_QUANTILES.INIT_INT64(x) AS sketch FROM UNNEST([1,2,3]) x UNION ALL SELECT KLL_QUANTILES.INIT_INT64(x) AS sketch FROM UNNEST([4,5,6]) x) SELECT KLL_QUANTILES.MERGE_INT64(sketch, 2) AS q FROM s", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"q":[1,3,6]})]);
    let weighted = engine.query("p", "SELECT KLL_QUANTILES.EXTRACT_POINT_INT64(KLL_QUANTILES.INIT_INT64(7, weight => 3), 0.5) AS v", &json!({})).unwrap();
    assert_eq!(weighted.rows, vec![json!({"v":7})]);
    let float = engine.query("p", "SELECT IS_NAN(KLL_QUANTILES.EXTRACT_POINT_FLOAT64(KLL_QUANTILES.INIT_FLOAT64(CAST('NaN' AS FLOAT64)), 0.0)) AS v", &json!({})).unwrap();
    assert_eq!(float.rows, vec![json!({"v":true})]);
    for sql in [
        "SELECT KLL_QUANTILES.INIT_INT64(1, 1000, 3)",
        "SELECT KLL_QUANTILES.INIT_INT64(1, wrong => 3)",
        "SELECT KLL_QUANTILES.INIT_INT64(1, weight => 0)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let high = engine.query("p", "SELECT KLL_QUANTILES.EXTRACT_INT64(KLL_QUANTILES.INIT_INT64(x, 100000), 2) AS q FROM UNNEST([1,2,3]) x", &json!({})).unwrap();
    assert_eq!(high.rows, vec![json!({"q":[1,2,3]})]);
    let weighted = engine.query("p", "SELECT KLL_QUANTILES.EXTRACT_POINT_INT64(KLL_QUANTILES.INIT_INT64(42, 100000, weight => 2147483647), 0.5) AS v", &json!({})).unwrap();
    assert_eq!(weighted.rows, vec![json!({"v":42})]);
    assert!(
        engine
            .query(
                "p",
                "SELECT KLL_QUANTILES.INIT_INT64(1, weight => 2147483648)",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT KLL_QUANTILES.INIT_INT64(1, 100001)",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT KLL_QUANTILES.EXTRACT_FLOAT64(KLL_QUANTILES.INIT_INT64(1), 2)",
                &json!({})
            )
            .is_err()
    );
}

#[test]
fn merge_external_sketch_with_local_samples() {
    let engine = Engine::open(None).unwrap();
    let sql = "WITH s AS (SELECT FROM_BASE64('CHEQCiAEigcYCBoQChoBASIBCioMEgoBAQEBAQEBAQEB') AS sketch UNION ALL SELECT KLL_QUANTILES.INIT_INT64(11)) SELECT KLL_QUANTILES.MERGE_INT64(sketch, 2) AS q, KLL_QUANTILES.MERGE_POINT_INT64(sketch, 1.0) AS mx FROM s";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"q":[1,6,11],"mx":11})]);
    let sql = "WITH s AS (SELECT FROM_BASE64('CHEQAiAKigcsCBoQChoIAAAAAADwWMAiCAAAAAAA0FjAKhIKEAAAAAAA8FjAAAAAAADQWMA=') AS sketch UNION ALL SELECT KLL_QUANTILES.INIT_FLOAT64(0.0)) SELECT KLL_QUANTILES.MERGE_FLOAT64(sketch, 2) AS q FROM s";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"q":[-99.75,-99.25,0.0]})]);
}

#[test]
fn relative_rank_uses_weighted_samples_and_nulls() {
    let engine = Engine::open(None).unwrap();
    let sql = "WITH s AS (SELECT KLL_QUANTILES.INIT_INT64(x, weight => w) AS sketch FROM UNNEST([STRUCT(1 AS x, 1 AS w), STRUCT(2 AS x, 2 AS w), STRUCT(3 AS x, 1 AS w), STRUCT(100 AS x, CAST(NULL AS INT64) AS w)]) ) SELECT KLL_QUANTILES.EXTRACT_RELATIVE_RANK_INT64(sketch, value => 2) AS lo, KLL_QUANTILES.EXTRACT_RELATIVE_RANK_INT64(sketch, value => 2, rank_type => 'MIDPOINT') AS mid, KLL_QUANTILES.EXTRACT_RELATIVE_RANK_INT64(sketch, value => 2, rank_type => 'FRACTION_LESS_THAN_OR_EQUAL') AS hi, KLL_QUANTILES.EXTRACT_RELATIVE_RANK_INT64(sketch, value => NULL) AS n FROM s";
    let r = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"lo":0.25,"mid":0.5,"hi":0.75,"n":null})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "FLOAT");
    let sql = "WITH s AS (SELECT KLL_QUANTILES.INIT_DOUBLE(x) AS sketch FROM UNNEST([CAST('NaN' AS DOUBLE), CAST('-inf' AS DOUBLE), 0.0, CAST('+inf' AS DOUBLE)]) x) SELECT KLL_QUANTILES.EXTRACT_RELATIVE_RANK_DOUBLE(sketch, value => CAST('NaN' AS DOUBLE), rank_type => 'FRACTION_LESS_THAN_OR_EQUAL') AS n, KLL_QUANTILES.EXTRACT_RELATIVE_RANK_DOUBLE(sketch, value => 0.0) AS z FROM s";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":0.25,"z":0.5})]
    );
    let sql = "SELECT KLL_QUANTILES.EXTRACT_RELATIVE_RANK_INT64(FROM_BASE64('CHEQCiAEigcYCBoQChoBASIBCioMEgoBAQEBAQEBAQEB'), value => 5) AS lo, KLL_QUANTILES.EXTRACT_RELATIVE_RANK_INT64(FROM_BASE64('CHEQCiAEigcYCBoQChoBASIBCioMEgoBAQEBAQEBAQEB'), value => 5, rank_type => 'FRACTION_LESS_THAN_OR_EQUAL') AS hi";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"lo":0.4,"hi":0.5})]
    );
    let sql = "WITH s AS (SELECT KLL_QUANTILES.INIT_INT64(x) AS sketch FROM UNNEST([1,2]) x UNION ALL SELECT KLL_QUANTILES.INIT_INT64(x) AS sketch FROM UNNEST([2,3]) x) SELECT KLL_QUANTILES.MERGE_RELATIVE_RANK_INT64(sketch, value => 2, rank_type => 'MIDPOINT') AS v FROM s";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":0.5})]
    );
    for sql in [
        "SELECT KLL_QUANTILES.EXTRACT_RELATIVE_RANK_INT64(KLL_QUANTILES.INIT_INT64(1), value => 1, rank_type => 'bad')",
        "SELECT KLL_QUANTILES.EXTRACT_RELATIVE_RANK_INT64(b'bad', value => 1)",
        "SELECT KLL_QUANTILES.INIT_INT64(1, weight => -1)",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}
