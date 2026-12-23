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

#[test]
fn streaming_hll_init_merge_and_errors() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT HLL_COUNT.EXTRACT(HLL_COUNT.INIT(x)) AS n FROM UNNEST([1, 2, 2, NULL]) x";
    assert_eq!(e.query("p", sql, &json!({})).unwrap().rows[0]["n"], 2);
    let sql = "SELECT HLL_COUNT.MERGE(sketch) AS n, HLL_COUNT.EXTRACT(HLL_COUNT.MERGE_PARTIAL(sketch)) AS p FROM (SELECT HLL_COUNT.INIT(x, 10) sketch FROM UNNEST([1,2]) x UNION ALL SELECT HLL_COUNT.INIT(x, 12) FROM UNNEST([2,3]) x)";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":3,"p":3})]
    );
    assert_eq!(e.query("p", "SELECT HLL_COUNT.MERGE(CAST(NULL AS BYTES)) AS n, HLL_COUNT.MERGE_PARTIAL(CAST(NULL AS BYTES)) AS p", &json!({})).unwrap().rows, vec![json!({"n":0,"p":null})]);
    assert!(
        e.query(
            "p",
            "SELECT HLL_COUNT.INIT(x, 9) FROM UNNEST([1]) x",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query("p", "SELECT HLL_COUNT.MERGE(b'bad')", &json!({}))
            .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT 42 AS v", &json!({})).unwrap().rows[0]["v"],
        42
    );
}

#[test]
fn hll_streams_typed_groups_and_bigquery_sketches() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT g, HLL_COUNT.EXTRACT(HLL_COUNT.INIT(v, 15)) AS n FROM UNNEST([STRUCT(1 AS g, 'a' AS v), STRUCT(1 AS g, 'b' AS v), STRUCT(2 AS g, 'b' AS v)]) GROUP BY g ORDER BY g";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"g":1,"n":2}), json!({"g":2,"n":1})]
    );
    let sql = "SELECT HLL_COUNT.MERGE(sketch) AS n FROM (SELECT FROM_BASE64('CHAQAhgCIAiCBw0QAhgKIA8yBZ2FAe8z') sketch UNION ALL SELECT FROM_BASE64('CHAQAhgCIAiCBw0QAhgKIA8yBZ2FAe8z'))";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["n"], 2);
    assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
    assert_eq!(
        e.query(
            "p",
            "SELECT HLL_COUNT.EXTRACT(HLL_COUNT.INIT(b'')) AS n",
            &json!({})
        )
        .unwrap()
        .rows[0]["n"],
        1
    );
}

#[test]
fn hll_large_parallel_groups_and_cancellation() {
    use std::sync::Arc;
    let e = Engine::open(None).unwrap();
    let rows = e.query("p", "SELECT x % 16 AS g, HLL_COUNT.EXTRACT(HLL_COUNT.INIT(x, 15)) AS n FROM range(250000) t(x) GROUP BY g ORDER BY g", &json!({})).unwrap().rows;
    assert_eq!(rows.len(), 16);
    for row in rows {
        let n = row["n"].as_i64().unwrap();
        assert!((14_000..17_000).contains(&n), "{n}");
    }
    let control = Arc::new(bq_engine::QueryCancellation::default());
    let worker = e.with_cancellation(control.clone());
    let handle = std::thread::spawn(move || {
        worker
            .query(
                "p",
                "SELECT HLL_COUNT.INIT(x) FROM range(1000000000) t(x)",
                &json!({}),
            )
            .is_err()
    });
    std::thread::sleep(std::time::Duration::from_millis(30));
    control.cancel();
    assert!(handle.join().unwrap());
    assert_eq!(
        e.query("p", "SELECT 42 AS v", &json!({})).unwrap().rows[0]["v"],
        42
    );
}

#[test]
fn hll_rejects_incompatible_types() {
    let e = Engine::open(None).unwrap();
    assert!(
        e.query("p", "SELECT HLL_COUNT.INIT(1.5)", &json!({}))
            .is_err()
    );
    assert!(e.query("p", "SELECT HLL_COUNT.MERGE(sketch) FROM (SELECT HLL_COUNT.INIT(1) sketch UNION ALL SELECT HLL_COUNT.INIT('a'))", &json!({})).is_err());
}

#[test]
fn hll_init_matches_google_documented_sketch_bytes() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT TO_BASE64(HLL_COUNT.INIT('customer_id_2', 10)) AS sketch",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["sketch"], "CHAQARgCIAuCBwsQARgKIA8yA/nkAQ==");
}

#[test]
fn safe_hll_extract_handles_invalid_sketch() {
    let e = Engine::open(None).unwrap();
    assert_eq!(
        e.query(
            "p",
            "SELECT SAFE.HLL_COUNT.EXTRACT(b'bad') AS n",
            &json!({})
        )
        .unwrap()
        .rows[0]["n"],
        json!(null)
    );
    assert!(
        e.query(
            "p",
            "SELECT SAFE.HLL_COUNT.EXTRACT(ERROR('boom'))",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT SAFE.HLL_COUNT.EXTRACT(CAST(NULL AS BYTES)) AS n",
            &json!({})
        )
        .unwrap()
        .rows[0]["n"],
        0
    );
    let parameters = json!({"parameterMode":"POSITIONAL","queryParameters":[{"parameterType":{"type":"BYTES"},"parameterValue":{"value":"CHAQAhgCIAiCBw0QAhgKIA8yBZ2FAe8z"}}]});
    assert_eq!(
        e.query("p", "SELECT SAFE.HLL_COUNT.EXTRACT(?) AS n", &parameters)
            .unwrap()
            .rows[0]["n"],
        2
    );
}
