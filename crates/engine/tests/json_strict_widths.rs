use bq_engine::Engine;
use serde_json::json;

#[test]
fn strict_json_integer_widths() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT INT32(JSON '7') AS a, UINT32(JSON '4294967295') AS b, UINT64(JSON '18446744073709551615') AS c", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":7,"b":4294967295u64,"c":18446744073709551615u64})]
    );
    for sql in [
        "SELECT INT32(JSON '2147483648')",
        "SELECT UINT32(JSON '-1')",
        "SELECT UINT64(JSON '1.5')",
        "SELECT INT32(JSON 'true')",
        "SELECT INT32_ARRAY(JSON '[1, null]')",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    assert!(
        engine
            .query(
                "p",
                "SELECT FLOAT_ARRAY(JSON '[18446744073709551615]', wide_number_mode=>'exact')",
                &json!({})
            )
            .is_err()
    );
    let safe = engine
        .query(
            "p",
            "SELECT SAFE.INT32(JSON '2147483648') AS n, SAFE.FLOAT(JSON '1e100') AS f",
            &json!({}),
        )
        .unwrap();
    assert_eq!(safe.rows, vec![json!({"n": null, "f": null})]);
}
