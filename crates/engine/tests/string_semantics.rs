use bq_engine::Engine;
use serde_json::json;

#[test]
fn soundex_initcap_and_edit_distance() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT REGEXP_CONTAINS(b'abc', b'b.') AS v", json!(true)),
        ("SELECT REGEXP_INSTR('abc', 'a(b)c') AS v", json!(2)),
        ("SELECT REGEXP_EXTRACT('abc', 'a(b)c') AS v", json!("b")),
        ("SELECT STARTS_WITH(b'abc', b'ab') AS v", json!(true)),
        ("SELECT ENDS_WITH(b'abc', b'bc') AS v", json!(true)),
        ("SELECT STRPOS(b'abc', b'bc') AS v", json!(2)),
        (r#"SELECT FORMAT("%'d", 1234567) AS v"#, json!("1,234,567")),
        (
            r#"SELECT FORMAT("%'+012.2f", 1234.5) AS v"#,
            json!("+0001,234.50"),
        ),
        ("SELECT SOUNDEX('Ashcraft') AS v", json!("A261")),
        ("SELECT INITCAP('aBc -d', ' -') AS v", json!("Abc -D")),
        ("SELECT EDIT_DISTANCE('𨉟€', '€€') AS v", json!(1)),
        ("SELECT EDIT_DISTANCE('abc', '', 2) AS v", json!(2)),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
}

#[test]
fn unary_concat_preserves_bytes_and_coerces_other_values() {
    let engine = Engine::open(None).unwrap();
    let literal = engine
        .query(
            "p",
            "SELECT CONCAT(CAST(NULL AS BYTES)) AS value",
            &json!({}),
        )
        .unwrap();
    assert_eq!(literal.schema["fields"][0]["type"], "BYTES");
    assert!(literal.rows[0]["value"].is_null());
    let result = engine
        .query(
            "p",
            "SELECT CONCAT(v) AS value FROM UNNEST([CAST(NULL AS BYTES), b'abc']) AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "BYTES");
    assert!(result.rows[0]["value"].is_null());
    assert_eq!(result.rows[1]["value"], "YWJj");
    let result = engine
        .query("p", "SELECT CONCAT(DATE '2020-10-10') AS value", &json!({}))
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "STRING");
    assert_eq!(result.rows[0]["value"], "2020-10-10");
    for (sql, expected) in [
        (
            "SELECT CONCAT(x) AS value FROM UNNEST([NULL]) x",
            json!(null),
        ),
        (
            "SELECT CONCAT(x) AS value FROM UNNEST([DATE '2020-10-10']) x",
            json!("2020-10-10"),
        ),
        (
            "SELECT CONCAT(x) AS value FROM UNNEST([DATETIME '2015-12-21 23:54:32']) x",
            json!("2015-12-21 23:54:32"),
        ),
        (
            "SELECT CONCAT(x) AS value FROM UNNEST([TIME '01:02:03.456789']) x",
            json!("01:02:03.456789"),
        ),
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.schema["fields"][0]["type"], "STRING", "{sql}");
        assert_eq!(result.rows[0]["value"], expected, "{sql}");
    }
}

#[test]
fn string_and_bytes_scalar_overloads() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT LENGTH(b'abc') AS v", json!(3)),
        ("SELECT OCTET_LENGTH('é') AS v", json!(2)),
        ("SELECT ASCII(b'abc') AS v", json!(97)),
        ("SELECT REVERSE(b'abc') AS v", json!("Y2Jh")),
        (
            "SELECT TRANSLATE(b'abcde', b'ad', b'x') AS v",
            json!("eGJjZQ=="),
        ),
        ("SELECT LPAD(b'abc', 5, b'xy') AS v", json!("eHlhYmM=")),
        ("SELECT RPAD('é', 3, '界') AS v", json!("é界界")),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|error| panic!("{sql}: {error:?}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
    for sql in [
        "SELECT LPAD(NULL, 3, 'x') AS v",
        "SELECT RPAD('x', 3, NULL) AS v",
        "SELECT LPAD(NULL, 3) AS v",
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.schema["fields"][0]["type"], "STRING");
        assert!(result.rows[0]["v"].is_null());
    }
    for sql in [
        "SELECT LPAD(NULL, 3, b'x') AS v",
        "SELECT RPAD(b'x', 3, NULL) AS v",
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.schema["fields"][0]["type"], "BYTES");
        assert!(result.rows[0]["v"].is_null());
    }
    for sql in [
        "SELECT LPAD(b'a', -1)",
        "SELECT RPAD(b'a', 3, b'')",
        "SELECT LPAD(b'a', 10485761)",
        "SELECT TRANSLATE(b'abc', b'aa', b'bc')",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}
