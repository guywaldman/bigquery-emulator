use serde_json::json;

#[test]
fn constructors_and_current_time() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT DATE(2025, 1, 2) AS d, TIME(12, 13, 14) AS t, DATETIME(2025, 1, 2, 12, 13, 14) AS dt, DATETIME(DATE '2025-01-02', TIME '12:13:14') AS joined, TIMESTAMP('2025-01-02 12:13:14+00') AS ts, DATE('2025-01-02') AS parsed, DATETIME('2025-01-02 12:13:14') AS parsed_dt", &json!({})).unwrap();
    let row = &result.rows[0];
    assert_eq!(row["d"], "2025-01-02");
    assert_eq!(row["t"], "12:13:14");
    assert_eq!(row["dt"], "2025-01-02T12:13:14");
    assert_eq!(row["joined"], row["dt"]);
    assert_eq!(row["parsed_dt"], row["dt"]);
    assert_eq!(row["parsed"], row["d"]);
    assert!(!row["ts"].is_null());
    let formatted = engine.query("p", "SELECT STRING(DATETIME '1234-01-02 21:22:23') AS d, STRING(TIME '01:02:03.456789') AS t, STRING(JSON '\"hello\"') AS j", &json!({})).unwrap();
    assert_eq!(
        formatted.rows[0],
        json!({"d":"1234-01-02 21:22:23", "t":"01:02:03.456789", "j":"hello"})
    );
    let current = engine.query("p", "SELECT CURRENT_DATE() AS d, CURRENT_TIME() AS t, CURRENT_DATETIME() AS dt, CURRENT_TIMESTAMP() AS ts", &json!({})).unwrap();
    let keywords = engine.query("p", "SELECT CURRENT_TIME = CURRENT_TIME() AS t, CURRENT_DATETIME = CURRENT_DATETIME() AS dt", &json!({})).unwrap();
    assert_eq!(keywords.rows[0], json!({"t": true, "dt": true}));
    assert_eq!(
        current.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["DATE", "TIME", "DATETIME", "TIMESTAMP"]
    );
    assert!(
        current.rows[0]
            .as_object()
            .unwrap()
            .values()
            .all(|v| !v.is_null())
    );
    let alias = engine
        .query(
            "p",
            "SELECT 1 AS timestamp, 2 AS datetime, 3 AS date, 4 AS time",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        alias.rows[0],
        json!({"timestamp":1,"datetime":2,"date":3,"time":4})
    );
}

#[test]
fn timezone_constructors_and_dst() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT DATE(TIMESTAMP '2024-01-01 01:00:00+00', 'America/Los_Angeles') AS d, TIME(TIMESTAMP '2024-01-01 01:00:00+00', '-08') AS t, DATETIME(TIMESTAMP '2024-01-01 01:00:00+00', 'America/Los_Angeles') AS dt, UNIX_SECONDS(TIMESTAMP('2024-03-10 02:30:00', 'America/Los_Angeles')) AS gap, UNIX_SECONDS(TIMESTAMP('2024-11-03 01:30:00', 'America/Los_Angeles')) AS overlap, DATE(TIMESTAMP '2024-01-01 01:00:00+00', 'Z') AS utc, CURRENT_DATE('UTC') AS current_d, CURRENT_DATETIME('+00:00') AS current_dt, CURRENT_TIME('UTC') AS current_t", &json!({})).unwrap();
    let row = &result.rows[0];
    assert_eq!(row["d"], "2023-12-31");
    assert_eq!(row["t"], "17:00:00");
    assert_eq!(row["dt"], "2023-12-31T17:00:00");
    assert_eq!(row["gap"], 1710066600i64);
    assert_eq!(row["overlap"], 1730622600i64);
    assert_eq!(row["utc"], "2024-01-01");
    assert!(
        !row["current_d"].is_null() && !row["current_dt"].is_null() && !row["current_t"].is_null()
    );
    assert!(
        engine
            .query(
                "p",
                "SELECT DATE(TIMESTAMP '2024-01-01 00:00:00+00', 'bad-zone')",
                &json!({})
            )
            .is_err()
    );
    let null = engine.query("p", "SELECT CURRENT_DATE(NULL) AS d, DATETIME(TIMESTAMP '2024-01-01 00:00:00+00', NULL) AS dt, TIME(TIMESTAMP '2024-01-01 00:00:00+00', NULL) AS t", &json!({})).unwrap();
    assert!(
        null.rows[0]["d"].is_null() && null.rows[0]["dt"].is_null() && null.rows[0]["t"].is_null()
    );
    let overlap = engine.query("p", "SELECT UNIX_SECONDS(TIMESTAMP_TRUNC(TIMESTAMP '2024-11-03 09:30:00+00', HOUR, 'America/Los_Angeles')) AS t", &json!({})).unwrap();
    assert_eq!(overlap.rows[0]["t"], 1730624400i64);
}

#[test]
fn temporal_arithmetic_truncation_and_arrays() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for expr in [
        "DATETIME_ADD(DATETIME '2024-01-31 12:34:56', INTERVAL 1 MONTH)",
        "TIME_ADD(TIME '23:30:00', INTERVAL 1 HOUR)",
        "TIMESTAMP_ADD(TIMESTAMP '2024-01-01 00:00:00+00', INTERVAL 1 HOUR)",
        "DATETIME_TRUNC(DATETIME '2024-01-02 12:34:56', HOUR)",
        "TIME_TRUNC(TIME '12:34:56', MINUTE)",
        "TIMESTAMP_TRUNC(TIMESTAMP '2024-01-01 01:23:00+00', DAY, 'America/Los_Angeles')",
        "GENERATE_DATE_ARRAY(DATE '2024-01-01', DATE '2024-01-03')",
        "GENERATE_TIMESTAMP_ARRAY(TIMESTAMP '2024-01-01 00:00:00+00', TIMESTAMP '2024-01-01 02:00:00+00', INTERVAL 1 HOUR)",
    ] {
        let sql = format!("SELECT {expr} AS x");
        assert!(
            engine.query("p", &sql, &json!({})).is_ok(),
            "{expr}: {:?}",
            googlesql::translate("p", None, &sql)
        );
    }
    let result = engine.query("p", "SELECT DATETIME_ADD(DATETIME '2024-01-31 12:34:56', INTERVAL 1 MONTH) AS dt, TIME_ADD(TIME '23:30:00', INTERVAL 1 HOUR) AS t, TIMESTAMP_ADD(TIMESTAMP '2024-01-01 00:00:00+00', INTERVAL 1 HOUR) AS ts, DATETIME_TRUNC(DATETIME '2024-01-02 12:34:56', HOUR) AS dtr, TIME_TRUNC(TIME '12:34:56', MINUTE) AS tr, TIMESTAMP_TRUNC(TIMESTAMP '2024-01-01 01:23:00+00', DAY, 'America/Los_Angeles') AS tsr, GENERATE_DATE_ARRAY(DATE '2024-01-01', DATE '2024-01-03') AS dates, GENERATE_TIMESTAMP_ARRAY(TIMESTAMP '2024-01-01 00:00:00+00', TIMESTAMP '2024-01-01 02:00:00+00', INTERVAL 1 HOUR) AS timestamps", &json!({})).unwrap();
    let row = &result.rows[0];
    assert_eq!(row["dt"], "2024-02-29T12:34:56");
    assert_eq!(row["t"], "00:30:00");
    assert_eq!(row["dtr"], "2024-01-02T12:00:00");
    assert_eq!(row["tr"], "12:34:00");
    assert_eq!(row["dates"].as_array().unwrap().len(), 3);
    assert_eq!(row["timestamps"].as_array().unwrap().len(), 3);
}

#[test]
fn timestamp_strings_share_timezone_rules_with_parameters() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for value in [
        "2025-01-01 UTC",
        "2024-03-10 02:30:00 America/Los_Angeles",
        "2024-11-03 01:30:00 America/Los_Angeles",
        "2025-01-01 01:00:00+01:00",
        "2025-01-01T01:00:00+0100",
        "2025-01-01T00:00:00Z",
    ] {
        let config = json!({"queryParameters":[{"name":"n","parameterType":{"type":"TIMESTAMP"},"parameterValue":{"value":value}}]});
        let sql = format!(
            "SELECT @n = TIMESTAMP('{value}') AS function_ok, @n = CAST('{value}' AS TIMESTAMP) AS cast_ok"
        );
        let result = engine
            .query("p", &sql, &config)
            .unwrap_or_else(|e| panic!("{value}: {e}"));
        assert_eq!(result.rows[0]["function_ok"], true, "{value}");
        assert_eq!(result.rows[0]["cast_ok"], true, "{value}");
    }
    let result = engine.query("p", "SELECT TIMESTAMP(DATE '2025-01-01') = TIMESTAMP '2025-01-01 00:00:00+00' AS d, TIMESTAMP(DATETIME '2025-01-01 00:00:00') = TIMESTAMP '2025-01-01 00:00:00+00' AS dt, TIMESTAMP(NULL) AS n", &json!({})).unwrap();
    assert_eq!(result.rows[0]["d"], true);
    assert_eq!(result.rows[0]["dt"], true);
    assert!(result.rows[0]["n"].is_null());
}
