use bq_engine::Engine;
use serde_json::json;

#[test]
fn strict_float64_from_json() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT FLOAT64(JSON '9.8') AS a, FLOAT64(JSON '18446744073709551615') AS b, FLOAT64(JSON '9007199254740992', wide_number_mode => 'exact') AS c, SAFE.FLOAT64(JSON '\"2\"') IS NULL AS d, FLOAT64(CAST(NULL AS JSON)) IS NULL AS n, TYPEOF(FLOAT64(JSON '1')) AS t";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":9.8,"b":18446744073709551616.0,"c":9007199254740992.0,"d":true,"n":true,"t":"FLOAT64"})
        ]
    );
    for q in [
        "SELECT FLOAT64(JSON '18446744073709551615', wide_number_mode => 'exact')",
        "SELECT FLOAT64(JSON '\"2\"')",
        "SELECT FLOAT64(JSON 'null')",
        "SELECT FLOAT64(JSON '1', wide_number_mode => 'EXACT')",
        "SELECT FLOAT64('1')",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
    for q in [
        "SELECT SAFE.INT64('1')",
        "SELECT SAFE.BOOL('true')",
        "SELECT SAFE.STRING(1)",
        "SELECT SAFE.FLOAT64(CAST(NULL AS STRING))",
        "SELECT SAFE.INT64_ARRAY(CAST(NULL AS STRING))",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
    let r = e.query("p", "SELECT INT64(NULL) IS NULL AS a, BOOL(NULL) IS NULL AS b, STRING(NULL) IS NULL AS c, FLOAT64(NULL) IS NULL AS d, INT64_ARRAY(NULL) IS NULL AS e", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":true,"b":true,"c":true,"d":true,"e":true})]
    );
}

#[test]
fn double_json_alias_supports_wide_number_modes_and_safe_errors() {
    let e = bq_engine::Engine::open(None).unwrap();
    let q = "SELECT DOUBLE(JSON '1.1') AS a, DOUBLE(JSON '18446744073709551615', wide_number_mode=>'round') AS b, SAFE.DOUBLE(JSON '18446744073709551615', wide_number_mode=>'exact') IS NULL AS c, TYPEOF(DOUBLE(JSON '1')) AS t";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":1.1,"b":18446744073709551616.0,"c":true,"t":"FLOAT64"})]
    );
    assert!(
        e.query(
            "p",
            "SELECT DOUBLE(JSON '18446744073709551615',wide_number_mode=>'exact')",
            &json!({})
        )
        .is_err()
    );
    assert!(e.query("p", "SELECT DOUBLE('1')", &json!({})).is_err());
}
