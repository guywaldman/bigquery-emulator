use bq_engine::Engine;
use serde_json::json;

#[test]
fn timestamp_extraction_and_difference_use_utc() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT EXTRACT(MONTH FROM TIMESTAMP '2024-03-01 00:30:00+00') AS utc_month, EXTRACT(MONTH FROM TIMESTAMP '2024-03-01 00:30:00+00' AT TIME ZONE 'America/Los_Angeles') AS local_month, EXTRACT(DAY FROM DATE '2024-02-29') AS day, EXTRACT(HOUR FROM TIME '12:34:56') AS hour, EXTRACT(MONTH FROM CAST(NULL AS TIMESTAMP)) AS missing";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"utc_month":3,"local_month":2,"day":29,"hour":12,"missing":null})]
    );
    let zone = json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let result = e.query("p", "SELECT EXTRACT(MONTH FROM TIMESTAMP '2024-03-01 00:30:00+00') AS local_month, EXTRACT(MONTH FROM TIMESTAMP '2024-03-01 00:30:00+00' AT TIME ZONE 'UTC') AS explicit_month, EXTRACT(DAY FROM DATE '2024-02-29') AS day", &zone).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"local_month":2,"explicit_month":3,"day":29})]
    );
    let sql = "SELECT DATETIME_DIFF(TIMESTAMP '2024-01-02 00:00:00+00', TIMESTAMP '2024-01-01 23:00:00+00', DAY) AS elapsed, DATETIME_DIFF(DATETIME '2024-01-02 00:00:00', DATETIME '2024-01-01 23:00:00', DAY) AS boundaries, DATETIME_DIFF(TIMESTAMP '2024-01-01 23:00:00+00', TIMESTAMP '2024-01-02 00:00:00+00', HOUR) AS backwards, DATE_DIFF(DATE '2024-03-01', DATE '2024-02-28', DAY) AS days";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"elapsed":0,"boundaries":1,"backwards":-1,"days":2})]
    );
    assert!(
        e.query(
            "p",
            "SELECT DATETIME_DIFF(TIMESTAMP '2024-01-01', TIMESTAMP '2023-01-01', MONTH)",
            &json!({})
        )
        .is_err()
    );
    let result = e.query("p", "SELECT CAST(INTERVAL 24 HOUR + DATE '1999-12-31' AS STRING) AS date_value, TYPEOF(INTERVAL 24 HOUR + DATE '1999-12-31') AS date_type, CAST(INTERVAL 1 YEAR + DATETIME '0201-02-02 02:02:02' AS STRING) AS datetime_value, TYPEOF(INTERVAL 1 YEAR + DATETIME '0201-02-02 02:02:02') AS datetime_type", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"date_value":"2000-01-01 00:00:00", "date_type":"DATETIME", "datetime_value":"0202-02-02 02:02:02", "datetime_type":"DATETIME"})
        ]
    );
}

#[test]
fn timestamp_interval_addition_works_in_both_orders() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT UNIX_MICROS(INTERVAL 1 SECOND + TIMESTAMP '1999-12-31 23:59:59.123456+00') AS left_value, UNIX_MICROS(TIMESTAMP '1999-12-31 23:59:59.123456+00' + INTERVAL 1 SECOND) AS right_value, TYPEOF(INTERVAL 1 SECOND + TIMESTAMP '1999-12-31 23:59:59+00') AS type";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"left_value":946684800123456_i64,"right_value":946684800123456_i64,"type":"TIMESTAMP"})
        ]
    );
}

#[test]
fn date_and_datetime_add_sub_follow_input_type() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(DATE_ADD(DATETIME '2000-01-01 12:34:56.123456', INTERVAL 1 HOUR) AS STRING) AS dt, TYPEOF(DATE_ADD(DATETIME '2000-01-01 12:34:56', INTERVAL 1 HOUR)) AS dt_type, CAST(DATE_SUB(DATE '2000-03-31', INTERVAL 1 MONTH) AS STRING) AS d, TYPEOF(DATE_SUB(DATE '2000-03-31', INTERVAL 1 MONTH)) AS date_type, UNIX_MICROS(DATETIME_ADD(TIMESTAMP '2000-01-01 00:00:00+00', INTERVAL 1 SECOND)) AS ts, TYPEOF(DATETIME_ADD(TIMESTAMP '2000-01-01 00:00:00+00', INTERVAL 1 SECOND)) AS ts_type, TYPEOF(DATETIME_ADD(NULL, INTERVAL 1 SECOND)) AS null_type";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"dt":"2000-01-01 13:34:56.123456","dt_type":"DATETIME","d":"2000-02-29","date_type":"DATE","ts":946684801000000_i64,"ts_type":"TIMESTAMP","null_type":"DATETIME"})
        ]
    );
}

#[test]
fn timestamp_range_literals_use_query_time_zone() {
    let e = Engine::open(None).unwrap();
    let config =
        json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let sql = "SELECT UNIX_MICROS(RANGE_START(RANGE<TIMESTAMP> '[2020-01-01, 2020-01-02)')) AS local, UNIX_MICROS(RANGE_START(RANGE<TIMESTAMP> '[2020-01-01 00:00:00+00, 2020-01-02)')) AS explicit";
    let result = e.query("p", sql, &config).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"local":1577865600000000_i64,"explicit":1577836800000000_i64})]
    );
}

#[test]
fn date_trunc_preserves_date_and_datetime_types() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(DATE_TRUNC(DATE '2024-02-29', MONTH) AS STRING) AS d, TYPEOF(DATE_TRUNC(DATE '2024-02-29', MONTH)) AS d_type, CAST(DATE_TRUNC(DATETIME '2024-02-29 12:34:56.123456', HOUR) AS STRING) AS dt, TYPEOF(DATE_TRUNC(DATETIME '2024-02-29 12:34:56.123456', HOUR)) AS dt_type, CAST(DATE_TRUNC(DATETIME '2024-02-29 12:34:56', WEEK) AS STRING) AS week";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"d":"2024-02-01", "d_type":"DATE", "dt":"2024-02-29 12:00:00", "dt_type":"DATETIME", "week":"2024-02-25 00:00:00"})
        ]
    );
}

#[test]
fn truncation_of_timestamp_uses_session_zone() {
    let e = Engine::open(None).unwrap();
    let config =
        json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let sql = "SELECT UNIX_MICROS(DATETIME_TRUNC(TIMESTAMP '2024-03-10 10:30:45+00', DAY)) AS day, UNIX_MICROS(DATETIME_TRUNC(TIMESTAMP '2024-03-10 10:30:45+00', HOUR)) AS hour, UNIX_MICROS(DATE_TRUNC(TIMESTAMP '2024-03-10 10:30:45+00', WEEK)) AS week, TYPEOF(DATETIME_TRUNC(TIMESTAMP '2024-03-10 10:30:45+00', DAY)) AS type";
    let r = e.query("p", sql, &config).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"day":1710057600000000_i64,"hour":1710064800000000_i64,"week":1710057600000000_i64,"type":"TIMESTAMP"})
        ]
    );
}

#[test]
fn date_and_datetime_arithmetic_reject_out_of_range_results() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT DATETIME_ADD(DATETIME '9999-12-31 23:59:59.999999', INTERVAL 1 MICROSECOND)",
        "SELECT DATETIME_SUB(DATETIME '0001-01-01 00:00:00', INTERVAL 1 MICROSECOND)",
        "SELECT DATE_ADD(DATE '9999-12-31', INTERVAL 1 DAY)",
        "SELECT DATE_SUB(DATE '0001-01-01', INTERVAL 1 DAY)",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn datetime_cast_accepts_lowercase_t_separator() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT CAST(CAST('2016-11-06t00:30:41.123456' AS DATETIME) AS STRING) AS lower, CAST(CAST('2016-11-06T00:30:41.123456' AS DATETIME) AS STRING) AS upper, SAFE_CAST('not a datetime' AS DATETIME) AS invalid", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"lower":"2016-11-06 00:30:41.123456", "upper":"2016-11-06 00:30:41.123456", "invalid":null})
        ]
    );
    assert!(
        e.query("p", "SELECT CAST('not a datetime' AS DATETIME)", &json!({}))
            .is_err()
    );
}

#[test]
fn civil_literals_and_casts_normalize_leap_seconds() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(TIME '23:59:60.123456' AS STRING) AS t1, CAST(CAST('12:59:60.123456' AS TIME) AS STRING) AS t2, CAST(DATETIME '2015-11-06 23:59:60.123456' AS STRING) AS d1, CAST(CAST('2015-11-06t12:59:60.5' AS DATETIME) AS STRING) AS d2, SAFE_CAST('12:59:60.1234567' AS TIME) AS invalid";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"t1":"00:00:00", "t2":"13:00:00", "d1":"2015-11-07 00:00:00", "d2":"2015-11-06 13:00:00", "invalid":null})
        ]
    );
    for sql in [
        "SELECT CAST('12:59:60.1234567' AS TIME)",
        "SELECT DATETIME '9999-12-31 23:59:60'",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn formatted_safe_cast_and_nanosecond_time_controls() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT SAFE_CAST(DATETIME '1234-05-06 07:08:09' AS STRING FORMAT 'TZH') AS a, SAFE_CAST(TIME '07:08:09' AS STRING FORMAT 'MM') AS b, CURRENT_TIME <= TIME '23:59:59.999999999' AS c, EXTRACT(MICROSECOND FROM TIME '12:34:56.999999999') AS micros";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":null,"b":null,"c":true,"micros":999999})]
    );
}

#[test]
fn civil_string_cast_pads_fraction_to_three_or_six_digits() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT CAST(TIME '01:02:03.12' AS STRING) AS t3, CAST(TIME '01:02:03.12345' AS STRING) AS t6, CAST(DATETIME '2006-01-02 01:02:03.12' AS STRING) AS d3, CAST(DATETIME '2006-01-02 01:02:03.12345' AS STRING) AS d6, CAST(TIME '01:02:03' AS STRING) AS whole", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"t3":"01:02:03.120","t6":"01:02:03.123450","d3":"2006-01-02 01:02:03.120","d6":"2006-01-02 01:02:03.123450","whole":"01:02:03"})
        ]
    );
}

#[test]
fn string_timestamp_respects_explicit_and_session_time_zones() {
    let e = Engine::open(None).unwrap();
    let config =
        json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let sql = "SELECT STRING(TIMESTAMP '2024-03-10 10:30:45+00') AS local, STRING(TIMESTAMP '2024-03-10 10:30:45+00', 'UTC') AS utc, STRING(CAST(NULL AS TIMESTAMP), 'UTC') AS n";
    let r = e.query("p", sql, &config).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"local":"2024-03-10 03:30:45-07","utc":"2024-03-10 10:30:45+00","n":null})]
    );
    assert!(
        e.query(
            "p",
            "SELECT STRING(DATETIME '2024-01-01 00:00:00', 'UTC')",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn civil_format_handles_iso_year_and_timestamp_zones() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT FORMAT_DATE('%D %T', DATETIME '1987-08-07 12:34:56') AS a, FORMAT_DATE('%j %g %%g', DATE '2021-01-01') AS b, FORMAT_DATETIME('%D %T', TIMESTAMP '2001-02-03 12:05:06+00', 'America/New_York') AS c, FORMAT_DATE('%g', CAST(NULL AS DATE)) AS n, FORMAT_DATETIME('%D %T', TIMESTAMP '2001-02-03 12:05:06+00', 'UTC+08') AS fixed";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":"08/07/87 12:34:56","b":"001 20 %g","c":"02/03/01 07:05:06","n":null,"fixed":"02/03/01 20:05:06"})
        ]
    );
}

#[test]
fn timestamp_format_handles_iso_year() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT FORMAT_TIMESTAMP('%D %g %%g', TIMESTAMP '2021-01-01 00:30:00+00') AS utc, FORMAT_TIMESTAMP('%F %T', TIMESTAMP '2021-01-01 00:30:00+00', 'America/Los_Angeles') AS local", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"utc":"01/01/21 20 %g", "local":"2020-12-31 16:30:00"})]
    );
}

#[test]
fn timestamp_add_coerces_string_literals_in_the_query_time_zone() {
    let e = Engine::open(None).unwrap();
    let config =
        json!({"connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]});
    let q = "SELECT UNIX_SECONDS(TIMESTAMP_ADD('2024-01-01 00:00:00', INTERVAL 1 HOUR)) a, UNIX_SECONDS(TIMESTAMP_SUB('2024-01-01 00:00:00+00', INTERVAL 1 HOUR)) b";
    assert_eq!(
        e.query("p", q, &config).unwrap().rows,
        vec![json!({"a":1704099600,"b":1704063600})]
    );
}
