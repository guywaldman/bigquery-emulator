use bq_engine::Engine;
use serde_json::json;

#[test]
fn bytes_aggregation() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT TO_HEX(STRING_AGG(x, b'\\x00' ORDER BY x)) AS v FROM UNNEST([b'\\xff',b'a']) x",
            "6100ff",
        ),
        (
            "SELECT TO_HEX(STRING_AGG(x ORDER BY x)) AS v FROM UNNEST([b'\\xff',b'a']) x",
            "612cff",
        ),
        (
            "SELECT TO_HEX(STRING_AGG(DISTINCT x, b'\\x00' ORDER BY x DESC LIMIT 2)) AS v FROM UNNEST([b'a',NULL,b'\\xff',b'a',b'b']) x",
            "ff0062",
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
    }
    let r = e
        .query(
            "p",
            "SELECT STRING_AGG(x) AS v FROM UNNEST([b'\\xff',NULL]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "BYTES");
    assert_eq!(r.rows[0]["v"], "/w==");
    for sql in [
        "SELECT STRING_AGG(x, CAST(NULL AS BYTES)) FROM UNNEST([b'a']) x",
        "SELECT STRING_AGG(x, CAST(NULL AS STRING)) FROM UNNEST(['a']) x",
    ] {
        let err = e.query("p", sql, &json!({})).err().expect(sql);
        assert_eq!(err.to_string(), "Illegal NULL separator in STRING_AGG");
    }
    let config = json!({"queryParameters":[{"name":"separator","parameterType":{"type":"BYTES"},"parameterValue":{"value":null}}]});
    let err = e
        .query("p", "SELECT STRING_AGG(b'b', @separator)", &config)
        .err()
        .unwrap();
    assert_eq!(err.to_string(), "Illegal NULL separator in STRING_AGG");
    for sql in [
        "SELECT STRING_AGG(x) AS v FROM UNNEST(ARRAY<BYTES>[]) x",
        "SELECT STRING_AGG(x) AS v FROM UNNEST([CAST(NULL AS BYTES)]) x",
        "SELECT STRING_AGG(x LIMIT 0) AS v FROM UNNEST([b'a']) x",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["v"], json!(null), "{sql}");
        assert_eq!(r.schema["fields"][0]["type"], "BYTES", "{sql}");
    }
    let r = e.query("p", "SELECT LENGTH(STRING_AGG(x, REPEAT(b'x', 6000000) LIMIT 2)) AS n FROM UNNEST([b'a',b'b']) x", &json!({})).unwrap();
    assert_eq!(r.rows[0]["n"], 6000002);
    assert!(
        e.query(
            "p",
            "SELECT STRING_AGG(x, REPEAT(b'x', 6000000) LIMIT 3) FROM UNNEST([b'a',b'b',b'c']) x",
            &json!({}),
        )
        .is_err()
    );
}

#[test]
fn string_agg_rejects_untyped_null_separator() {
    let e = Engine::open(None).unwrap();
    for q in [
        "SELECT STRING_AGG('a', NULL)",
        "SELECT STRING_AGG(b'a', NULL)",
        "SELECT STRING_AGG('a', NULL ORDER BY 1)",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}
