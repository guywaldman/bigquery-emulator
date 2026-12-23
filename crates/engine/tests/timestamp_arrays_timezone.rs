use bq_engine::Engine;
use serde_json::json;

#[test]
fn typed_timestamp_arrays_use_session_timezone() {
    let e = Engine::open(None).unwrap();
    let config =
        json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let sql = "SELECT UNIX_MICROS(a[OFFSET(0)]) AS local, UNIX_MICROS(a[OFFSET(1)]) AS explicit, a[OFFSET(2)] IS NULL AS n FROM (SELECT ARRAY<TIMESTAMP>['2013-02-01 12:34:56.789012', '2014-09-11 01:01:01.001001 UTC', NULL] AS a)";
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"local":1359750896789012_i64,"explicit":1410397261001001_i64,"n":true})]
    );
    let sql = "SELECT ARRAY_LENGTH(ARRAY<TIMESTAMP>[]) AS n";
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"n":0})]
    );
    let sql =
        "SELECT UNIX_SECONDS(ARRAY<TIMESTAMP>[TIMESTAMP '1970-01-01 00:00:00+00'][OFFSET(0)]) AS v";
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"v":0})]
    );
    assert!(e.query("p", "SELECT ARRAY<TIMESTAMP>[1]", &config).is_err());
}
