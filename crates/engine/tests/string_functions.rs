use bq_engine::Engine;
use serde_json::json;

#[test]
fn regexp_normalization_and_safe_utf8() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT REGEXP_INSTR('abc123',r'[0-9]+') AS x", json!(4)),
        ("SELECT REGEXP_INSTR('éxéx', 'x', 2, 2) AS x", json!(4)),
        (
            "SELECT REGEXP_INSTR('abc123', '[0-9]+', 1, 1, 1) AS x",
            json!(7),
        ),
        ("SELECT REGEXP_INSTR('abc', 'z') AS x", json!(0)),
        (
            "SELECT LENGTH(NORMALIZE(CHR(101)||CHR(769),NFC)) AS x",
            json!(1),
        ),
        ("SELECT LENGTH(NORMALIZE('é', NFD)) AS x", json!(2)),
        ("SELECT NORMALIZE('①', NFKC) AS x", json!("1")),
        ("SELECT LENGTH(NORMALIZE('①', NFKD)) AS x", json!(1)),
        (
            "SELECT LENGTH(SAFE_CONVERT_BYTES_TO_STRING(b'\\xff')) AS x",
            json!(1),
        ),
    ] {
        let result = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(result.rows[0]["x"], expected, "{sql}");
    }
    assert!(
        e.query("p", "SELECT REGEXP_INSTR('a','a',0)", &json!({}))
            .is_err()
    );
}
