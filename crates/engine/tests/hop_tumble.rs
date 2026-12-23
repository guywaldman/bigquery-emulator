use bq_engine::Engine;
use serde_json::json;

#[test]
fn timestamp_windows_and_validation() {
    let e = Engine::open(None).unwrap();
    let tumble = e.query("p", "WITH t AS (SELECT TIMESTAMP '1969-12-31 23:59:59+00' AS ts UNION ALL SELECT CAST(NULL AS TIMESTAMP)) SELECT UNIX_SECONDS(window_start) s, UNIX_SECONDS(window_end) e FROM TUMBLE(TABLE t, 'ts', INTERVAL 2 SECOND) ORDER BY s", &json!({})).unwrap();
    assert_eq!(
        tumble.rows,
        vec![json!({"s":null,"e":null}), json!({"s":-2,"e":0})]
    );
    let hop = e.query("p", "WITH t AS (SELECT TIMESTAMP '1970-01-01 00:00:03+00' AS ts) SELECT UNIX_SECONDS(window_start) s, UNIX_SECONDS(window_end) e FROM HOP(TABLE t, 'ts', INTERVAL 4 SECOND, INTERVAL 2 SECOND) ORDER BY s", &json!({})).unwrap();
    assert_eq!(hop.rows, vec![json!({"s":0,"e":4}), json!({"s":2,"e":6})]);
    let origin = e.query("p", "WITH t AS (SELECT TIMESTAMP '1970-01-01 00:00:03+00' AS ts) SELECT UNIX_SECONDS(window_start) s FROM TUMBLE(TABLE t, 'ts', INTERVAL 4 SECOND, origin => TIMESTAMP '1970-01-01 00:00:01+00')", &json!({})).unwrap();
    assert_eq!(origin.rows, vec![json!({"s":1})]);
    let micro = e.query("p", "WITH t AS (SELECT TIMESTAMP '9999-12-30 00:00:00.000003+00' ts) SELECT UNIX_MICROS(window_start) AS s, UNIX_MICROS(window_end) AS e FROM TUMBLE(TABLE t, 'ts', INTERVAL 2 MICROSECOND)", &json!({})).unwrap();
    assert_eq!(
        micro.rows,
        vec![json!({"s":253402128000000002_i64,"e":253402128000000004_i64})]
    );
    let replaced = e.query("p", "WITH t AS (SELECT TIMESTAMP '1970-01-01 00:00:03+00' ts, 'old' window_start, 'old' window_end, 9 AS keep) SELECT * FROM TUMBLE(TABLE t, 'ts', INTERVAL 2 SECOND)", &json!({})).unwrap();
    assert_eq!(
        replaced.rows,
        vec![
            json!({"ts":"3.000000000", "keep":9, "WINDOW_START":"2.000000000", "WINDOW_END":"4.000000000"})
        ]
    );
    let boundary_input = e.query("p", "WITH t AS (SELECT TIMESTAMP '1970-01-01 00:00:03+00' AS window_start, 9 AS keep) SELECT * FROM TUMBLE(TABLE t, 'window_start', INTERVAL 2 SECOND)", &json!({})).unwrap();
    assert_eq!(
        boundary_input.rows,
        vec![json!({"keep":9, "WINDOW_START":"2.000000000", "WINDOW_END":"4.000000000"})]
    );
    for sql in [
        "WITH t AS (SELECT TIMESTAMP '2000-01-01 00:00:00+00' ts) SELECT COUNT(*) FROM TUMBLE(TABLE t, 'ts', INTERVAL 0 SECOND)",
        "WITH t AS (SELECT TIMESTAMP '2000-01-01 00:00:00+00' ts) SELECT * FROM HOP(TABLE t, 'ts', INTERVAL 1 SECOND, INTERVAL 2 SECOND)",
        "WITH t AS (SELECT DATETIME '2000-01-01 00:00:00' ts) SELECT COUNT(*) FROM TUMBLE(TABLE t, 'ts', INTERVAL 1 SECOND)",
        "WITH t AS (SELECT TIMESTAMP '9999-12-31 23:59:59+00' ts) SELECT COUNT(*) FROM TUMBLE(TABLE t, 'ts', INTERVAL 1 DAY)",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}
