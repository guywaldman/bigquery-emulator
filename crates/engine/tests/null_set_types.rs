use bq_engine::Engine;
use serde_json::json;

#[test]
fn untyped_null_defaults_to_integer_and_typed_nulls_are_preserved() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT NULL AS a",
        "SELECT NULL AS a FULL UNION DISTINCT CORRESPONDING SELECT NULL AS b",
        "SELECT NULL AS a FULL EXCEPT DISTINCT CORRESPONDING BY (a,b) SELECT NULL AS b",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert!(
            r.schema["fields"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["type"] == "INTEGER"),
            "{sql}: {}",
            r.schema
        );
    }
    let r = e
        .query(
            "p",
            "SELECT CAST(NULL AS STRING) AS s, CAST(NULL AS FLOAT64) AS f",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "STRING");
    assert_eq!(r.schema["fields"][1]["type"], "FLOAT");
    let r = e
        .query(
            "p",
            "SELECT CONCAT('aaa',NULL) AS s, CONCAT(b'a',NULL) AS b, CONCAT(NULL,NULL) AS n",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "STRING");
    assert_eq!(r.schema["fields"][1]["type"], "BYTES");
    assert_eq!(r.schema["fields"][2]["type"], "STRING");
    assert_eq!(r.rows[0], json!({"s":null,"b":null,"n":null}));
    let config = json!({"queryParameters":[{"name":"s","parameterType":{"type":"STRING"},"parameterValue":{"value":null}}]});
    let r = e.query("p", "SELECT @s IN UNNEST(['a','b','c']) AS a, @s IN UNNEST(CAST(NULL AS ARRAY<STRING>)) AS b", &config).unwrap();
    assert_eq!(r.rows[0], json!({"a":null,"b":false}));
}

#[test]
fn nested_null_concat_does_not_duplicate_operands() {
    let mut expr = String::from("'x'");
    for _ in 0..20 {
        expr = format!("CONCAT({expr}, NULL)");
    }
    let sql = format!("SELECT {expr} AS v");
    let translated = googlesql::translate("p", None, &sql).unwrap().0;
    assert!(translated.len() < 15_000);
    let r = Engine::open(None)
        .unwrap()
        .query("p", &sql, &json!({}))
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "STRING");
    assert!(r.rows[0]["v"].is_null());
}

#[test]
fn deeply_nested_functions_are_bounded() {
    for depth in [21, 32, 48, 64, 70] {
        let mut expr = String::from("'x'");
        for _ in 0..depth {
            expr = format!("CONCAT({expr}, NULL)");
        }
        let result = googlesql::translate("p", None, &format!("SELECT {expr}"));
        match result {
            Ok(_) => assert_eq!(depth, 21),
            Err(error) if depth < 70 => {
                assert_eq!(error, "bitwise expression nesting limit exceeded")
            }
            Err(error) => assert_eq!(error, "function nesting limit exceeded"),
        }
    }
}
