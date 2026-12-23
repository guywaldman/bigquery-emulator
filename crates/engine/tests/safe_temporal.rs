use bq_engine::Engine;
use serde_json::json;

#[test]
fn safe_functions() {
    let engine = Engine::open(None).unwrap();
    for expr in [
        "SAFE.SUBSTR('abc',1,-1)",
        "SAFE.REGEXP_EXTRACT('abc','[')",
        "SAFE.PARSE_JSON('invalid')",
        "SAFE.PARSE_DATE('%Y-%m-%d','2024-02-30')",
        "SAFE.PARSE_TIMESTAMP('%Y-%m-%d','invalid')",
        "SAFE.PARSE_NUMERIC('invalid')",
        "SAFE.SQRT(NULL)",
        "SAFE.LN(NULL)",
        "SAFE.INT64(JSON '10.1')",
        "SAFE.PARSE_TIMESTAMP('%Y-%m-%d','2024-01-01','bad/timezone')",
    ] {
        let r = engine
            .query("p", &format!("SELECT {expr} AS x"), &json!({}))
            .unwrap_or_else(|e| panic!("{expr}: {e:?}"));
        assert!(r.rows[0]["x"].is_null(), "{expr}: {:?}", r.rows[0]);
    }
    let r = engine
        .query(
            "p",
            "SELECT SAFE.SUBSTR('abc',1,2) AS s, SAFE.PARSE_DATE('%Y-%m-%d','2024-02-29') AS d",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["s"], "ab");
    assert_eq!(r.rows[0]["d"], "2024-02-29");
}

#[test]
fn last_days_and_timestamp_timezone() {
    let engine = Engine::open(None).unwrap();
    for (part, expected) in [
        ("MONTH", "2024-02-29"),
        ("QUARTER", "2024-03-31"),
        ("YEAR", "2024-12-31"),
        ("WEEK", "2024-02-10"),
        ("WEEK(MONDAY)", "2024-02-11"),
        ("ISOWEEK", "2024-02-11"),
        ("ISOYEAR", "2024-12-29"),
    ] {
        let sql = format!("SELECT LAST_DAY(DATE '2024-02-10', {part}) AS d");
        let r = engine
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{part}: {e:?}"));
        assert_eq!(r.rows[0]["d"], expected, "{part}");
    }
    let r = engine.query("p", "SELECT FORMAT_TIMESTAMP('%H:%M', TIMESTAMP '2024-01-01 01:00:00+00', 'America/Los_Angeles') AS winter, FORMAT_TIMESTAMP('%H:%M', TIMESTAMP '2024-07-01 01:00:00+00', 'America/Los_Angeles') AS summer", &json!({})).unwrap();
    assert_eq!(r.rows[0]["winter"], "17:00");
    assert_eq!(r.rows[0]["summer"], "18:00");
}

#[test]
fn parsed_timestamps() {
    let engine = Engine::open(None).unwrap();
    for (expr, expected) in [
        (
            "PARSE_TIMESTAMP('%Y-%m-%d %H:%M', '2024-01-01 01:00')",
            1704070800,
        ),
        (
            "PARSE_TIMESTAMP('%Y-%m-%d %H:%M', '2024-01-01 01:00', 'America/Los_Angeles')",
            1704099600,
        ),
        (
            "PARSE_TIMESTAMP('%Y-%m-%d %H:%M %z', '2024-01-01 01:00 +0200')",
            1704063600,
        ),
    ] {
        let r = engine
            .query(
                "p",
                &format!("SELECT UNIX_SECONDS({expr}) AS n"),
                &json!({}),
            )
            .unwrap_or_else(|e| panic!("{expr}: {e:?}"));
        assert_eq!(r.rows[0]["n"], expected, "{expr}");
    }
}

#[test]
fn safe_does_not_suppress_argument_errors() {
    let engine = Engine::open(None).unwrap();
    for expr in [
        "ERROR('bad')",
        "SAFE.SUBSTR(ERROR('bad'),1,2)",
        "SAFE.SUBSTR(ERROR('bad'),1,-1)",
        "SAFE.PARSE_JSON(ERROR('bad'))",
        "SAFE.SQRT(1/0)",
        "SAFE.PARSE_DATE('%F',CAST(1/0 AS STRING))",
    ] {
        assert!(
            engine
                .query("p", &format!("SELECT {expr}"), &json!({}))
                .is_err(),
            "{expr}"
        );
    }
}

#[test]
fn calendar_edges_and_nulls() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT LAST_DAY(DATE '2015-12-31', ISOYEAR) AS x",
            "2016-01-03",
        ),
        (
            "SELECT LAST_DAY(DATE '2021-01-01', ISOYEAR) AS x",
            "2021-01-03",
        ),
        (
            "SELECT LAST_DAY(DATE '2024-02-10', WEEK(WEDNESDAY)) AS x",
            "2024-02-13",
        ),
    ] {
        let r = engine.query("p", sql, &json!({})).unwrap();
        assert_eq!(r.rows[0]["x"], expected);
    }
    for sql in [
        "SELECT LAST_DAY(CAST(NULL AS DATE), YEAR) AS x",
        "SELECT SAFE.SUBSTR('abc', NULL, 2) AS x",
        "SELECT SAFE.PARSE_TIMESTAMP('%Y', NULL) AS x",
    ] {
        let r = engine.query("p", sql, &json!({})).unwrap();
        assert!(r.rows[0]["x"].is_null(), "{sql}");
    }
}

#[test]
fn safe_date_does_not_hide_argument_errors() {
    let engine = Engine::open(None).unwrap();
    let error = match engine.query(
        "p",
        "SELECT SAFE.PARSE_DATE('%Y-%m-%d', CAST(1/0 AS STRING))",
        &json!({}),
    ) {
        Ok(_) => panic!("expected argument error"),
        Err(error) => error,
    };
    assert!(
        format!("{error:?}").contains("Division by zero"),
        "{error:?}"
    );
}

#[test]
fn safe_substr_bytes() {
    let engine = Engine::open(None).unwrap();
    let r = engine
        .query("p", "SELECT SAFE.SUBSTR(b'abc', 1, 2) AS x", &json!({}))
        .unwrap();
    assert_eq!(r.rows[0]["x"], "YWI=");
}

#[test]
fn date_time_format_shorthand() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT FORMAT_DATE('%F', DATE '2024-02-29') AS x",
            "2024-02-29",
        ),
        ("SELECT FORMAT_TIME('%T', TIME '12:34:56') AS x", "12:34:56"),
        (
            "SELECT FORMAT_DATETIME('%F %T', DATETIME '2024-02-29 12:34:56') AS x",
            "2024-02-29 12:34:56",
        ),
        (
            "SELECT FORMAT_TIMESTAMP('%%F %F %%T %T', TIMESTAMP '2024-02-29 12:34:56+00') AS x",
            "%F 2024-02-29 %T 12:34:56",
        ),
        ("SELECT PARSE_DATE('%F', '2024-02-29') AS x", "2024-02-29"),
        (
            "SELECT PARSE_DATE('%%F %F', '%F 2024-02-29') AS x",
            "2024-02-29",
        ),
        (
            "SELECT CAST(PARSE_TIME('%T', '12:34:56') AS STRING) AS x",
            "12:34:56",
        ),
        (
            "SELECT CAST(PARSE_DATETIME('%F %T', '2024-02-29 12:34:56') AS STRING) AS x",
            "2024-02-29 12:34:56",
        ),
        (
            "SELECT FORMAT_TIMESTAMP('%F %T', PARSE_TIMESTAMP('%F %T', '2024-02-29 12:34:56')) AS x",
            "2024-02-29 12:34:56",
        ),
    ] {
        let r = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(r.rows[0]["x"], expected, "{sql}");
    }
    let r = engine
        .query(
            "p",
            "SELECT SAFE.PARSE_DATE('%F', '2024-02-30') AS x",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows[0]["x"].is_null());
    assert!(
        engine
            .query("p", "SELECT PARSE_DATE('%F', '2024-02-30')", &json!({}))
            .is_err()
    );
    assert!(
        engine
            .query("p", "SELECT PARSE_TIME('%T', '25:00:00')", &json!({}))
            .is_err()
    );
}

#[test]
fn safe_json_preserves_argument_error() {
    let engine = Engine::open(None).unwrap();
    let error = match engine.query(
        "p",
        "SELECT SAFE.PARSE_JSON(CAST(CAST('bad' AS INT64) AS STRING))",
        &json!({}),
    ) {
        Ok(_) => panic!("expected argument error"),
        Err(error) => error,
    };
    assert!(!format!("{error:?}").contains("Invalid query"), "{error:?}");
    let r = engine
        .query(
            "p",
            "SELECT SAFE.PARSE_JSON('not json') AS x, SAFE.PARSE_JSON('{\"x\":1}') AS y",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows[0]["x"].is_null());
    assert_eq!(r.rows[0]["y"], "{\"x\":1}");
}

#[test]
fn safe_math_with_volatile_arguments() {
    let engine = Engine::open(None).unwrap();
    let r = engine.query("p", "SELECT COUNT(DISTINCT y) AS n FROM (SELECT SAFE.SQRT(RAND()) y FROM UNNEST(GENERATE_ARRAY(1,100)) x)", &json!({})).unwrap();
    assert!(r.rows[0]["n"].as_i64().unwrap() > 1);

    for sql in [
        "SELECT SAFE.SQRT(RAND()) AS x",
        "SELECT SAFE.LN(RAND()) AS x",
        "SELECT SAFE.SQRT(SUM(x)) AS x FROM UNNEST([1,3]) x",
        "SELECT SAFE.SQRT(x) AS x FROM UNNEST([1,4]) x",
    ] {
        let result = engine.query("p", sql, &json!({})).unwrap();
        assert!(result.rows.iter().all(|row| !row["x"].is_null()), "{sql}");
    }
}

#[test]
fn parse_defaults_fractional_seconds_and_signed_time_boundaries() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT PARSE_DATE('%m-%d','02-15') AS d, UNIX_MICROS(PARSE_TIMESTAMP('%Y-%m-%d %H:%M:%E6S','1970-01-01 00:00:00.123456')) AS a, UNIX_MICROS(PARSE_TIMESTAMP('%Y-%m-%d %H:%M:%E*S','1970-01-01 00:00:00.123456')) AS b, UNIX_MICROS(PARSE_TIMESTAMP('%Y-%m-%d %H:%M:%E*S','1970-01-01 00:00:00')) AS c, TIME_DIFF(TIME '00:00:00',TIME '23:00:00',HOUR) AS h, TIME_DIFF(TIME '01:00:00',TIME '00:59:59.999999',HOUR) AS f, TIME_DIFF(TIME '00:59:59.999999',TIME '01:00:00',HOUR) AS r";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"d":"1970-02-15","a":123456,"b":123456,"c":0,"h":-23,"f":1,"r":-1})]
    );
    for query in [
        "SELECT PARSE_DATE('%Y''x''%m''x''%d', '2024''x''02''x''15') AS d",
        r#"SELECT PARSE_DATE("%Y-%m-%d", '2024-02-15') AS d"#,
        "SELECT PARSE_DATE('%Y' || '-%m-%d', '2024-02-15') AS d",
    ] {
        assert_eq!(
            e.query("p", query, &json!({})).unwrap().rows,
            vec![json!({"d":"2024-02-15"})]
        );
    }
    for (part, expected) in [
        ("MICROSECOND", 1000001),
        ("MILLISECOND", 1000),
        ("SECOND", 1),
        ("MINUTE", 0),
        ("HOUR", 0),
    ] {
        let q = format!("SELECT TIME_DIFF(TIME '00:00:01.000001',TIME '00:00:00',{part}) AS v");
        assert_eq!(
            e.query("p", &q, &json!({})).unwrap().rows,
            vec![json!({"v":expected})]
        );
    }
}

#[test]
fn format_text_null_is_literal_null() {
    let e = Engine::open(None).unwrap();
    let result = e
        .query(
            "p",
            "SELECT FORMAT('%t', CAST(NULL AS INT64)) AS a, FORMAT('%T', CAST(NULL AS INT64)) AS b",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"a":"NULL","b":"NULL"})]);
}

#[test]
fn format_arrays_and_null_elements() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT FORMAT('%t', [1, NULL, 3]) AS a, FORMAT('%T', [1, 2, 3]) AS b, FORMAT('%t', ['a', NULL, 'b']) AS c, FORMAT('%T', ['a', NULL, 'b']) AS d, FORMAT('%t', CAST(NULL AS ARRAY<INT64>)) AS n, FORMAT('%t', ARRAY<INT64>[]) AS empty";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":"[1, NULL, 3]","b":"[1, 2, 3]","c":"[a, NULL, b]","d":"[\"a\", NULL, \"b\"]","n":"NULL","empty":"[]"})
        ]
    );
    let mixed = e
        .query(
            "p",
            "SELECT FORMAT('%T', a) AS v FROM (SELECT [1, 2.5, NULL] AS a)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(mixed.rows, vec![json!({"v":"[1.0, 2.5, NULL]"})]);
}
