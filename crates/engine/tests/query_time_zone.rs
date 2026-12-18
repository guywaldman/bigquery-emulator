use bq_engine::Engine;
use serde_json::json;

#[test]
fn explicit_query_time_zone_applies_without_leaking() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT UNIX_MICROS(TIMESTAMP '1970-01-01 00:00:00') AS lit, UNIX_MICROS(TIMESTAMP('1970-01-01 00:00:00')) AS ctor, FORMAT_TIMESTAMP('%F %T', TIMESTAMP '1970-01-01 00:00:00+00') AS formatted, CAST(DATE(TIMESTAMP '1970-01-01 00:00:00+00') AS STRING) AS day";
    let zone = json!({"connectionProperties":[{"key":"time_zone","value":"Pacific/Chatham"}]});
    let rows = e.query("p", q, &zone).unwrap().rows;
    assert_eq!(rows[0]["lit"], -45900000000_i64);
    assert_eq!(rows[0]["ctor"], -45900000000_i64);
    assert_eq!(rows[0]["formatted"], "1970-01-01 12:45:00");
    assert_eq!(rows[0]["day"], "1970-01-01");
    let rows = e.query("p", "SELECT UNIX_MICROS(CAST(s AS TIMESTAMP)) AS v, SAFE_CAST('bad' AS TIMESTAMP) AS invalid FROM (SELECT '1970-01-01 00:00:00' AS s)", &zone).unwrap().rows;
    assert_eq!(rows[0]["v"], -45900000000_i64);
    assert!(rows[0]["invalid"].is_null());
    let rows = e.query("p", "SELECT UNIX_MICROS(TIMESTAMP '1970-01-01 00:00:00+00') AS explicit, CAST(TIMESTAMP '1970-01-01 00:00:00.123456+00' AS STRING) AS formatted", &zone).unwrap().rows;
    assert_eq!(rows[0]["explicit"], 0);
    assert_eq!(rows[0]["formatted"], "1970-01-01 12:45:00.123456+12:45");
    let row = e
        .query(
            "p",
            "SELECT CAST(42 AS STRING) AS n, CAST(DATE '2020-01-02' AS STRING) AS d",
            &zone,
        )
        .unwrap()
        .rows
        .remove(0);
    assert_eq!(row["n"], "42");
    assert_eq!(row["d"], "2020-01-02");
    let row = e
        .query(
            "p",
            "SELECT CAST(DATE('2020-01-02') AS STRING) AS d, CAST(TIME('12:34:56') AS STRING) AS t",
            &zone,
        )
        .unwrap()
        .rows
        .remove(0);
    assert_eq!(row["d"], "2020-01-02");
    assert_eq!(row["t"], "12:34:56");
    let row = e
        .query(
            "p",
            "SELECT CAST(CAST(TIMESTAMP '1969-12-31 23:59:59+00' AS DATE) AS STRING) AS d",
            &zone,
        )
        .unwrap()
        .rows
        .remove(0);
    assert_eq!(row["d"], "1970-01-01");
    let row = e.query("p", "SELECT UNIX_MICROS(CAST(DATETIME '1970-01-01 00:00:00' AS TIMESTAMP)) AS ts, CAST(CAST(TIMESTAMP '1969-12-31 23:59:59+00' AS DATETIME) AS STRING) AS dt, CAST(DATE(DATETIME '1969-12-31 23:59:59') AS STRING) AS d", &zone).unwrap().rows.remove(0);
    assert_eq!(row["ts"], -45900000000_i64);
    assert_eq!(row["dt"], "1970-01-01 12:44:59");
    assert_eq!(row["d"], "1969-12-31");
    assert!(
        e.query("p", "SELECT SAFE_CAST(ERROR('bad') AS TIMESTAMP)", &zone)
            .is_err()
    );
    let utc = e.query("p", q, &json!({})).unwrap().rows;
    assert_eq!(utc[0]["lit"], 0);
    assert_eq!(utc[0]["formatted"], "1970-01-01 00:00:00");
    assert!(
        e.query(
            "p",
            "SELECT 1",
            &json!({"connectionProperties":[{"key":"time_zone","value":"invalid/zone"}]})
        )
        .is_err()
    );
}

#[test]
fn query_time_zones_are_isolated_across_threads() {
    let engine = Engine::open(None).unwrap();
    std::thread::scope(|scope| {
        for (zone, expected) in [
            ("Etc/GMT+7", 25_200_000_000_i64),
            ("Asia/Kolkata", -19_800_000_000_i64),
            ("UTC", 0),
        ] {
            let engine = engine.clone();
            scope.spawn(move || {
                let config = json!({"connectionProperties":[{"key":"time_zone","value":zone}]});
                for _ in 0..4 {
                    let rows = engine.query("p", "SELECT UNIX_MICROS(TIMESTAMP '1970-01-01 00:00:00') AS v, CAST(TIMESTAMP '1969-12-31 23:59:59.999999+00' AS STRING) AS f", &config).unwrap().rows;
                    assert_eq!(rows[0]["v"], expected);
                    if zone == "UTC" { assert_eq!(rows[0]["f"], "1969-12-31 23:59:59.999999+00"); }
                }
            });
        }
    });
}

#[test]
fn system_time_zone_is_scoped_to_script_or_session() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT @@time_zone AS zone, UNIX_MICROS(TIMESTAMP '1970-01-01 00:00:00') AS ts";
    let row = e
        .query(
            "p",
            &format!("SET @@time_zone = 'Asia/Kolkata'; {sql}"),
            &json!({}),
        )
        .unwrap()
        .rows
        .remove(0);
    assert_eq!(row["zone"], "Asia/Kolkata");
    assert_eq!(row["ts"], -19_800_000_000_i64);
    let row = e.query("p", "DECLARE time_zone STRING DEFAULT 'ordinary'; SET @@time_zone = 'UTC'; SELECT time_zone AS local, @@time_zone AS system", &json!({})).unwrap().rows.remove(0);
    assert_eq!(row["local"], "ordinary");
    assert_eq!(row["system"], "UTC");
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows[0]["zone"],
        "UTC"
    );
    e.create_session("p", "one").unwrap();
    e.create_session("p", "two").unwrap();
    let one = json!({"__sessionId":"one"});
    let two = json!({"__sessionId":"two"});
    e.query("p", "SET @@time_zone = 'Asia/Kolkata'", &one)
        .unwrap();
    let row = e.query("p", sql, &one).unwrap().rows.remove(0);
    assert_eq!(row["zone"], "Asia/Kolkata");
    assert_eq!(row["ts"], -19_800_000_000_i64);
    assert_eq!(e.query("p", sql, &two).unwrap().rows[0]["zone"], "UTC");
    assert!(
        e.query("p", "SET @@time_zone = 'invalid/zone'", &one)
            .is_err()
    );
    assert_eq!(
        e.query("p", sql, &one).unwrap().rows[0]["zone"],
        "Asia/Kolkata"
    );
    let override_config =
        json!({"__sessionId":"one", "connectionProperties":[{"key":"time_zone", "value":"UTC"}]});
    let row = e.query("p", sql, &override_config).unwrap().rows.remove(0);
    assert_eq!(row["zone"], "UTC");
    assert_eq!(row["ts"], 0);
    assert_eq!(
        e.query("p", sql, &one).unwrap().rows[0]["zone"],
        "Asia/Kolkata"
    );
}

#[test]
fn formatted_temporal_casts_use_query_and_explicit_time_zones() {
    let e = Engine::open(None).unwrap();
    let config = json!({"connectionProperties":[{"key":"time_zone","value":"Etc/GMT+7"}]});
    let sql = "SELECT UNIX_MICROS(CAST('2134-05-06' AS TIMESTAMP FORMAT 'yyyy-mm-dd')) AS a, UNIX_MICROS(CAST('2134-05-06' AS TIMESTAMP FORMAT 'yyyy-mm-dd' AT TIME ZONE '-08')) AS b, CAST('1234-05-06 07:08:09' AS DATETIME FORMAT 'yyyy-mm-dd hh24:mi:ss') AS c, CAST(CAST('07:08:09' AS TIME FORMAT 'hh24:mi:ss') AS STRING) AS d, SAFE_CAST('bad' AS TIMESTAMP FORMAT 'yyyy-mm-dd') AS bad";
    let row = e.query("p", sql, &config).unwrap().rows.remove(0);
    assert_eq!(row["a"], 5_186_185_200_000_000_i64);
    assert_eq!(
        row["b"].as_i64().unwrap() - row["a"].as_i64().unwrap(),
        3_600_000_000
    );
    assert_eq!(row["c"], "1234-05-06T07:08:09");
    assert_eq!(row["d"], "07:08:09");
    assert!(row["bad"].is_null());
    let sql = "SELECT CAST(DATETIME '1234-05-06 07:08:09.123456' AS STRING FORMAT 'HH24:MI:SS.FF6 DD/MM/YYYY') AS civil, CAST(TIMESTAMP '1234-05-06 07:08:09-10' AS STRING FORMAT 'HH12:MI:SS PM DD/MM/YYYY TZH:TZM' AT TIME ZONE '-08:00') AS zoned, CAST('2020-06-03 00:00:53.123456' AS DATETIME FORMAT 'YYYY-MM-DD HH24:MI:SS.FF6') AS parsed";
    let row = e.query("p", sql, &json!({})).unwrap().rows.remove(0);
    assert_eq!(row["civil"], "07:08:09.123456 06/05/1234");
    assert_eq!(row["zoned"], "09:08:09 AM 06/05/1234 -08:00");
    assert_eq!(row["parsed"], "2020-06-03T00:00:53.123456");
}

#[test]
fn formatted_fractions_and_input_offsets() {
    let e = Engine::open(None).unwrap();
    for digits in 1..=6 {
        let sql = format!(
            "SELECT CAST(CAST('01:02:03.123456' AS TIME FORMAT 'HH24:MI:SS.FF{digits}') AS STRING FORMAT 'HH24:MI:SS.FF{digits}') AS v"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        let expected = [
            "01:02:03.1",
            "01:02:03.12",
            "01:02:03.123",
            "01:02:03.1235",
            "01:02:03.12346",
            "01:02:03.123456",
        ];
        assert_eq!(result.rows[0]["v"], expected[digits - 1]);
    }
    let sql = "SELECT UNIX_MICROS(CAST('1970-01-01 05:30:00+05:30' AS TIMESTAMP FORMAT 'YYYY-MM-DD HH24:MI:SSTZH:TZM' AT TIME ZONE '-08')) AS a, UNIX_MICROS(CAST('1970-01-01 08:00:00+08' AS TIMESTAMP FORMAT 'YYYY-MM-DD HH24:MI:SSTZH')) AS b, UNIX_MICROS(CAST('2021-11-07 01:30:00' AS TIMESTAMP FORMAT 'YYYY-MM-DD HH24:MI:SS' AT TIME ZONE 'America/Los_Angeles')) AS c, SAFE_CAST('bad' AS TIME FORMAT 'HH24:MI:SS.FF1') AS bad";
    let row = e.query("p", sql, &json!({})).unwrap().rows.remove(0);
    assert_eq!(row["a"], 0);
    assert_eq!(row["b"], 0);
    assert_eq!(row["c"], 1_636_273_800_000_000_i64);
    assert!(row["bad"].is_null());
    let sql = "SELECT CAST(TIMESTAMP '2021-03-14 09:59:59.999999+00' AS STRING FORMAT 'HH24:MI:SS.FF1 TZH:TZM' AT TIME ZONE 'America/Los_Angeles') AS v";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows[0]["v"],
        "03:00:00.0 -07:00"
    );
    let sql = "SELECT CAST(s AS DATE FORMAT f) AS v FROM UNNEST([STRUCT('2024-02-29' AS s, 'YYYY-MM-DD' AS f), STRUCT('01/03/2024' AS s, 'DD/MM/YYYY' AS f)]) ORDER BY v";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["v"], "2024-02-29");
    assert_eq!(result.rows[1]["v"], "2024-03-01");
    for sql in [
        "SELECT SAFE_CAST(TIME '07:08:09' AS STRING FORMAT 'MM') AS v",
        "SELECT SAFE_CAST('1234' AS DATETIME FORMAT 'TZH') AS v",
        "SELECT SAFE_CAST('1234' AS TIMESTAMP FORMAT 'YYYY' AT TIME ZONE 'abc') AS v",
    ] {
        assert!(e.query("p", sql, &json!({})).unwrap().rows[0]["v"].is_null());
    }
}
