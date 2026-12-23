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
fn formatted_byte_casts() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT CAST(b'abc' AS STRING FORMAT 'base32') AS v",
            json!("MFRGG==="),
        ),
        (
            "SELECT CAST('MFRGG===' AS BYTES FORMAT 'base32') AS v",
            json!("YWJj"),
        ),
        (
            "SELECT CAST(b'abc' AS STRING FORMAT 'base8') AS v",
            json!("30261143"),
        ),
        (
            "SELECT SAFE_CAST('invalid' AS BYTES FORMAT 'base32') AS v",
            json!(null),
        ),
        ("SELECT JSON_EXTRACT('{\"a\": 1}', '$.a') AS v", json!("1")),
        (
            "SELECT SPLIT_SUBSTR('##a##b', '##', -2, 2) AS v",
            json!("a##b"),
        ),
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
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

#[test]
fn internal_primitive_conversions_preserve_types_and_reject_unsupported_values() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected_type, expected) in [
        ("SELECT FROM_PROTO(TRUE) AS v", "BOOLEAN", json!(true)),
        ("SELECT FROM_PROTO(b'abc') AS v", "BYTES", json!("YWJj")),
        ("SELECT FROM_PROTO('abc') AS v", "STRING", json!("abc")),
        (
            "SELECT FROM_PROTO(CAST(12.3 AS FLOAT64)) AS v",
            "FLOAT",
            json!(12.3),
        ),
        ("SELECT BIT_CAST_TO_INT64(-3) AS v", "INTEGER", json!(-3)),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|error| panic!("{sql}: {error:?}"));
        assert_eq!(result.schema["fields"][0]["type"], expected_type);
        assert_eq!(result.rows[0]["v"], expected);
    }
    for sql in [
        "SELECT FROM_PROTO(STRUCT(1 AS x))",
        "SELECT BIT_CAST_TO_INT64(CAST(1.2 AS FLOAT64))",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn regex_positions_and_json_pretty_printing() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT REGEXP_EXTRACT('xyzabc', '^abc', 4) AS v",
            json!(null),
        ),
        ("SELECT REGEXP_INSTR('aaa', 'a*', 2, 2) AS v", json!(0)),
        (
            "SELECT REGEXP_REPLACE('T€T', '', 'K') AS v",
            json!("KTK€KTK"),
        ),
        (
            "SELECT REGEXP_REPLACE(b'banana', b'(.)a(.)', b'\\x5c1\\x5c2') AS v",
            json!("Ym5hbmE="),
        ),
        (
            "SELECT TO_JSON_STRING(CAST(NULL AS INT64)) AS v",
            json!("null"),
        ),
        ("SELECT TO_JSON_STRING(-0.0) AS v", json!("0")),
        (
            "SELECT TO_JSON_STRING(STRUCT(1 AS a, 2 AS b), TRUE) AS v",
            json!("{\n  \"a\": 1,\n  \"b\": 2\n}"),
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|error| panic!("{sql}: {error:?}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
}

#[test]
fn base32_chr_and_edit_distance_options() {
    let engine = Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT TO_BASE32(b'foo') AS encoded, FROM_BASE32('MZXW6===') AS decoded, CHR(0) AS zero, EDIT_DISTANCE('kitten', 'sitting', max_distance => 2) AS distance", &json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"encoded":"MZXW6===","decoded":"Zm9v","zero":"","distance":2})
    );
    assert!(
        engine
            .query("p", "SELECT FROM_BASE32('!')", &json!({}))
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT EDIT_DISTANCE('a','b',max_distance => -1)",
                &json!({})
            )
            .is_err()
    );
    let r = engine.query("p", "SELECT EDIT_DISTANCE(b'\\xffabc', b'\\xffaxc', max_distance => 1) AS d, EDIT_DISTANCE('abc', 'xyz', max_distance => 0) AS zero", &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"d":1,"zero":0}));
    let r = engine.query("p", "SELECT EDIT_DISTANCE(REPEAT('a', 50000), CONCAT(REPEAT('a', 49999), 'b'), max_distance => 2) AS d", &json!({})).unwrap();
    assert_eq!(r.rows[0]["d"], 1);
    for (sql, expected) in [
        (
            "SELECT EDIT_DISTANCE('kitten', 'sitting', 9223372036854775807) AS v",
            json!(3),
        ),
        ("SELECT EDIT_DISTANCE('🦀é', '🦀e') AS v", json!(1)),
        (
            "SELECT EDIT_DISTANCE(b'\\xff\\x00', b'\\xff\\x01') AS v",
            json!(1),
        ),
        (
            "SELECT EDIT_DISTANCE('a', 'b', CAST(NULL AS INT64)) AS v",
            json!(null),
        ),
        ("SELECT TO_BASE32(b'\\xff\\x00') AS v", json!("74AA====")),
        ("SELECT FROM_BASE32('') AS v", json!("")),
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
    for input in [
        "MY======MY======",
        "M=Y=====",
        "MZ======",
        "my======",
        "MY=====",
    ] {
        let sql = format!("SELECT FROM_BASE32('{input}')");
        assert!(engine.query("p", &sql, &json!({})).is_err(), "{input}");
    }
}

#[test]
fn split_bytes_preserves_binary_values() {
    let engine = Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT SPLIT(b'\\xff\\x00a\\x00', b'\\x00') AS parts, SPLIT(b'\\xffa', b'') AS each, SPLIT('a,b', ',') AS text", &json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"parts":["/w==","YQ==",""],"each":["/w==","YQ=="],"text":["a","b"]})
    );
    assert_eq!(r.schema["fields"][0]["type"], "BYTES");
    assert_eq!(r.schema["fields"][0]["mode"], "REPEATED");
    let r = engine.query("p", r"SELECT REGEXP_EXTRACT(b'\xff\x00a', br'(\x00.)') AS x, REGEXP_EXTRACT(b'\xff\x00a', rb'(\x00.)') AS y", &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"x":"AGE=","y":"AGE="}));
    assert!(
        r.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["type"] == "BYTES")
    );
    let r = engine.query("p", r"SELECT NULL LIKE 'x%' AS null_left, 'abc' LIKE NULL AS null_pattern, 'é' LIKE '_' AS one_char, b'\xff\x80' LIKE b'_' AS one_byte, b'a_b' NOT LIKE ALL (br'a\_b', b'x%') AS all_negated, (STRUCT('abc' AS value)).value LIKE 'a%' AS nested", &json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"null_left":null,"null_pattern":null,"one_char":true,"one_byte":false,"all_negated":false,"nested":true})
    );
}

#[test]
fn like_handles_escaped_wildcards_and_binary() {
    let e = Engine::open(None).unwrap();
    let sql = r"SELECT 'a_b' LIKE r'a\_b' AS a, 'a%b' LIKE r'a\%b' AS b, 'é' LIKE '_' AS unicode, b'\xff\x00a' LIKE b'__a' AS bytes, b'a_b' LIKE br'a\_b' AS escaped, b'\xffa' NOT LIKE b'_b' AS negated, b'a_b' LIKE ANY (br'a\_b', b'x%') AS quantified";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"a":true,"b":true,"unicode":true,"bytes":true,"escaped":true,"negated":true,"quantified":true})
    );
}

#[test]
fn string_literals_preserve_embedded_nul() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            r"SELECT 'é\x00z' AS value, LENGTH('\x00') AS n, CONCAT('a\u0000','b') AS joined",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"value":"é\u{0}z", "n":1, "joined":"a\u{0}b"})]
    );
}
