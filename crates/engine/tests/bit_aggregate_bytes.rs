use bq_engine::Engine;
use serde_json::json;

#[test]
fn bytes_bit_aggregates_and_windows() {
    let e = Engine::open(None).unwrap();
    let r=e.query("p", "SELECT BIT_AND(x) AS a, BIT_OR(x) AS o, BIT_XOR(x) AS z, BIT_XOR(DISTINCT x) AS d FROM UNNEST([b'aa', b'ab', b'aa', NULL]) x", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":"YWA=","o":"YWM=","z":"YWI=","d":"AAM="})]
    );
    for f in r.schema["fields"].as_array().unwrap() {
        assert_eq!(f["type"], "BYTES");
    }
    let r = e
        .query(
            "p",
            "SELECT BIT_OR(x) OVER () AS v FROM UNNEST([b'aa', b'ab']) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":"YWM="}), json!({"v":"YWM="})]);
    let r=e.query("p", "SELECT BIT_AND(x) AS a, BIT_OR(x) AS o, BIT_XOR(DISTINCT x) AS z FROM UNNEST([1,2,1,NULL]) x", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":0,"o":3,"z":3})]);
    assert!(
        e.query(
            "p",
            "SELECT BIT_AND(x) FROM UNNEST([b'a',b'aa']) x",
            &json!({})
        )
        .is_err()
    );
    let r = e.query("p", "SELECT BIT_OR(x WHERE keep) AS v FROM UNNEST([STRUCT(b'a' AS x, TRUE AS keep), STRUCT(b'b' AS x, FALSE AS keep)])", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":"YQ=="})]);
    let r = e
        .query("p", "SELECT BIT_OR(CAST(NULL AS BYTES)) AS v", &json!({}))
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":null})]);
    assert_eq!(r.schema["fields"][0]["type"], "BYTES");
    let r = e
        .query(
            "p",
            "SELECT BIT_AND(x) AS a, BIT_OR(x) AS o, BIT_XOR(x) AS z FROM UNNEST([b'',b'',NULL]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"a":"","o":"","z":""})]);
    assert!(
        e.query(
            "p",
            "SELECT BIT_OR(x) FROM UNNEST([b'',b'a']) x",
            &json!({})
        )
        .is_err()
    );
    let r = e.query("p", "SELECT BIT_AND(DISTINCT CAST(x AS UINT64)) AS a, BIT_OR(CAST(x AS UINT64)) AS o, BIT_XOR(CAST(x AS UINT64)) AS z FROM UNNEST([1,2,1]) x", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":0,"o":3,"z":2})]);
    let r = e
        .query("p", "SELECT BIT_AND(CAST(NULL AS UINT64)) AS a", &json!({}))
        .unwrap();
    assert_eq!(r.rows, vec![json!({"a":null})]);
}

#[test]
fn bytes_bit_aggregate_modes() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT BIT_AND(x, mode => 'PAD') AS a, BIT_OR(x, mode => 'PAD') AS o, BIT_XOR(x, mode => 'PAD') AS z FROM UNNEST([b'\\x01\\x02', b'\\x01', b'\\x01\\x02\\x03', NULL]) x", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":"AQAA", "o":"AQID", "z":"AQAD"})]);
    for field in r.schema["fields"].as_array().unwrap() {
        assert_eq!(field["type"], "BYTES");
    }
    let r = e
        .query(
            "p",
            "SELECT BIT_XOR(DISTINCT x, mode => 'PAD') AS v FROM UNNEST([b'a', b'aa', b'a']) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":"AGE="})]);
    let r = e
        .query(
            "p",
            "SELECT BIT_OR(x, mode => 'PAD') AS v FROM UNNEST([CAST(NULL AS BYTES)]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":null})]);
    for mode in ["'STRICT'", "NULL", "'INVALID'"] {
        assert!(
            e.query(
                "p",
                &format!("SELECT BIT_OR(x, mode => {mode}) FROM UNNEST([b'a', b'aa']) x"),
                &json!({})
            )
            .is_err()
        );
    }
    let r = e
        .query(
            "p",
            "SELECT BIT_OR(x, mode => 'STRICT') AS v FROM UNNEST([b'a', b'b']) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":"Yw=="})]);
    let r = e
        .query(
            "p",
            "SELECT BIT_OR(x, mode => 'PAD') OVER () AS v FROM UNNEST([b'a', b'aa']) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":"YWE="}), json!({"v":"YWE="})]);
    let r = e.query("p", "SELECT BIT_OR(x, mode => 'PAD') OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS v FROM UNNEST([b'a', b'aa', b'b']) x WITH OFFSET i ORDER BY i", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"v":"YQ=="}),
            json!({"v":"YWE="}),
            json!({"v":"Y2E="})
        ]
    );
    let config = json!({"queryParameters":[{"name":"mode", "parameterType":{"type":"STRING"}, "parameterValue":{"value":"PAD"}}]});
    let r = e
        .query(
            "p",
            "SELECT BIT_XOR(x, mode => @mode) AS v FROM UNNEST([b'a', b'aa']) x",
            &config,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":"AGE="})]);
}
