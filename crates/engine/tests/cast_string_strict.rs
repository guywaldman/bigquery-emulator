use bq_engine::Engine;
use serde_json::json;

#[test]
fn strict_string_casts() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT CAST('TrUe' AS BOOL) a,CAST('FALSE' AS BOOL) b,SAFE_CAST('yes' AS BOOL) c,SAFE_CAST('1' AS BOOL) d,SAFE_CAST('t' AS BOOL) e,SAFE_CAST('1.5' AS INT64) f,SAFE_CAST('1e3' AS INT64) g,CAST('-42' AS INT64) h,CAST('0x10' AS INT64) i,CAST(1.5 AS INT64) j", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":true,"b":false,"c":null,"d":null,"e":null,"f":null,"g":null,"h":-42,"i":16,"j":2})
        ]
    );
    for sql in [
        "SELECT CAST('yes' AS BOOL)",
        "SELECT CAST('1' AS BOOL)",
        "SELECT CAST('t' AS BOOL)",
        "SELECT CAST('1.5' AS INT64)",
        "SELECT CAST('1e3' AS INT64)",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let r = e.query("p", "SELECT CAST(0 AS BOOL) a,CAST(-2 AS BOOL) b,CAST(ROW_NUMBER() OVER() % 2 AS BOOL) c,CAST(BIGNUMERIC '2.5' AS INT64) d", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":false,"b":true,"c":true,"d":3})]);
    let r = e.query("p", "SELECT IFERROR(CAST('yes' AS BOOL),true) a,NULLIFERROR(CAST('1.5' AS INT64)) b,IF(TRUE,42,CAST('1.5' AS INT64)) c", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":true,"b":null,"c":42})]);
    let error = e
        .query("p", "SELECT CAST(9223372036854775808 AS INT64)", &json!({}))
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "INT64 cast out of range: 9223372036854775808"
    );
}

#[test]
fn timestamp_string_requires_microsecond_precision() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT CAST('2024-01-01 00:00:00.1234567+00' AS TIMESTAMP)",
        "SELECT CAST(s AS TIMESTAMP) FROM (SELECT '2024-01-01 00:00:00.1234567+00' AS s)",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let r = e.query("p", "SELECT SAFE_CAST(s AS TIMESTAMP) AS a,CAST('2024-01-01 00:00:00.123456+00' AS TIMESTAMP) AS b FROM (SELECT '2024-01-01 00:00:00.1234567+00' AS s)", &json!({})).unwrap();
    assert!(r.rows[0]["a"].is_null());
    assert_eq!(r.rows[0]["b"], "1704067200.123456000");
}
