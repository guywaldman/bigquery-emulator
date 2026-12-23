use bq_engine::Engine;
use serde_json::json;

#[test]
fn instr_string_and_bytes() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT INSTR('абаба', 'ба', 1, 2) AS n", 4),
        ("SELECT INSTR('abcdef', 'cd', -2) AS n", 3),
        ("SELECT INSTR('banana', 'ana', 1, 2) AS n", 4),
        (
            "SELECT INSTR(CAST('zгl' AS BYTES), CAST('г' AS BYTES)) AS n",
            2,
        ),
        ("SELECT INSTR(b'xx', b'', -1) AS n", 3),
        ("SELECT INSTR('', '', 2) AS n", 0),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(result.rows[0]["n"], expected, "{sql}");
    }
    let result = engine
        .query(
            "p",
            "SELECT INSTR(CAST(NULL AS STRING), 'x') AS n",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["n"].is_null());
    assert!(
        engine
            .query("p", "SELECT INSTR('x', 'x', 0)", &json!({}))
            .is_err()
    );
}
