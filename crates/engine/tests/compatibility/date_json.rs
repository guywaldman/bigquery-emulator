use bq_engine::Engine;
use serde_json::{Value, json};
fn scalar(engine: &Engine, expression: &str) -> Value {
    let r = engine
        .query("p", &format!("SELECT {expression} AS v"), &json!({}))
        .unwrap_or_else(|e| panic!("{expression}: {e}"));
    r.rows[0]["v"].clone()
}
#[test]
fn date_week_boundaries_and_timestamp_elapsed_units() {
    let e = Engine::open(None).unwrap();
    for (expr, value) in [
        ("DATE_TRUNC(DATE '2025-01-01', WEEK)", "2024-12-29"),
        ("DATE_TRUNC(DATE '2025-01-01', WEEK(MONDAY))", "2024-12-30"),
        ("DATE_TRUNC(DATE '2025-01-01', ISOWEEK)", "2024-12-30"),
        ("DATE_TRUNC(DATE '2025-01-01', ISOYEAR)", "2024-12-30"),
    ] {
        assert_eq!(scalar(&e, expr), value, "{expr}");
    }
    assert_eq!(
        scalar(&e, "DATE_DIFF(DATE '2025-01-05', DATE '2025-01-04', WEEK)"),
        1
    );
    assert_eq!(
        scalar(&e, "DATE_DIFF(DATE '2025-01-04', DATE '2025-01-05', WEEK)"),
        -1
    );
    assert_eq!(
        scalar(
            &e,
            "DATETIME_DIFF(DATETIME '2025-01-05 00:00:00', DATETIME '2025-01-04 23:59:59', WEEK)"
        ),
        1
    );
    assert_eq!(
        scalar(
            &e,
            "TIMESTAMP_DIFF(TIMESTAMP '2025-01-01 01:00:00+00', TIMESTAMP '2025-01-01 00:59:01+00', HOUR)"
        ),
        0
    );
    assert_eq!(
        scalar(
            &e,
            "TIMESTAMP_DIFF(TIMESTAMP '2025-01-01 00:59:01+00', TIMESTAMP '2025-01-01 01:00:00+00', SECOND)"
        ),
        -59
    );
    assert_eq!(
        scalar(&e, "UNIX_SECONDS(TIMESTAMP '1969-12-31 23:59:59.5+00')"),
        -1
    );
    assert_eq!(
        scalar(&e, "UNIX_MILLIS(TIMESTAMP '1969-12-31 23:59:59.9995+00')"),
        -1
    );
    assert_eq!(scalar(&e, "UNIX_MICROS(TIMESTAMP_MILLIS(123))"), 123000);
    assert_eq!(scalar(&e, "UNIX_SECONDS(TIMESTAMP_SECONDS(123))"), 123);
    assert_eq!(
        scalar(&e, "UNIX_SECONDS(TIMESTAMP_SECONDS(1704067200))"),
        1704067200
    );
    let result = e
        .query("p", "SELECT TIMESTAMP_MICROS(123) AS t", &json!({}))
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "TIMESTAMP");
}
#[test]
fn json_scalar_and_aggregate_nulls() {
    let e = Engine::open(None).unwrap();
    assert!(scalar(&e, "JSON_VALUE(JSON '{\"k\":[1,2]}', '$.k')").is_null());
    assert_eq!(scalar(&e, "JSON_VALUE(JSON '{\"k\":2.5}', '$.k')"), "2.5");
    assert_eq!(
        scalar(&e, "JSON_QUERY(JSON '{\"k\":[1,2]}', '$.k')"),
        "[1,2]"
    );
    assert_eq!(scalar(&e, "JSON_QUERY(JSON '{\"k\":null}', '$.k')"), "null");
    assert_eq!(scalar(&e, "LAX_INT64(JSON '\"32\"')"), 32);
    assert_eq!(scalar(&e, "LAX_INT64(JSON 'true')"), 1);
    assert!(scalar(&e, "LAX_INT64(JSON '\"bad\"')").is_null());
    assert_eq!(
        scalar(
            &e,
            "(SELECT ARRAY_AGG(x IGNORE NULLS ORDER BY x) FROM UNNEST([NULL,2,3,1]) AS x)"
        ),
        json!([1, 2, 3])
    );
    assert!(
        scalar(
            &e,
            "(SELECT ARRAY_AGG(x IGNORE NULLS) FROM UNNEST([NULL]) AS x)"
        )
        .is_null()
    );
}

#[test]
fn json_query_preserves_input_type_and_window_validation() {
    let e = Engine::open(None).unwrap();
    let result=e.query("p", "SELECT JSON_QUERY('{\"k\":[1,2]}', '$.k') AS text_result, JSON_QUERY(JSON '{\"k\":null}', '$.k') AS json_result, JSON_QUERY('{\"k\":null}', '$.k') AS text_null", &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "STRING");
    assert_eq!(result.schema["fields"][1]["type"], "JSON");
    assert_eq!(result.rows[0]["text_result"], "[1,2]");
    assert_eq!(result.rows[0]["json_result"], "null");
    assert!(result.rows[0]["text_null"].is_null());
    assert_eq!(
        scalar(&e, "ARRAY_AGG('ignore nulls')"),
        json!(["ignore nulls"])
    );
    assert!(
        e.query("p", "SELECT ARRAY_AGG(1 IGNORE NULLS) OVER()", &json!({}))
            .is_err()
    );
    assert!(
        e.query("p", "SELECT STRING_AGG(DISTINCT 'a') OVER()", &json!({}))
            .is_err()
    );
}

#[test]
fn temporal_subtraction_returns_intervals() {
    let engine = Engine::open(None).unwrap();
    for (expression, expected) in [
        ("DATE '2025-01-02' - DATE '2025-01-01'", "0-0 1 0:0:0"),
        ("DATE '2025-01-01' - DATE '2025-01-02'", "0-0 -1 0:0:0"),
        (
            "DATETIME '2025-01-02 01:02:03.25' - DATETIME '2025-01-01 00:00:00'",
            "0-0 1 1:2:3.25",
        ),
        (
            "TIMESTAMP '2025-01-01 00:00:00+00' - TIMESTAMP '2025-01-01 00:00:01.5+00'",
            "0-0 0 -0:0:1.5",
        ),
        ("- INTERVAL 14 MONTH", "-1-2 0 0:0:0"),
        (
            "INTERVAL '14 months -5 days -01:02:03.25'",
            "1-2 -5 -1:2:3.25",
        ),
    ] {
        let result = engine
            .query("p", &format!("SELECT {expression} AS v"), &json!({}))
            .unwrap_or_else(|e| panic!("{expression}: {e}"));
        assert_eq!(
            result.schema["fields"][0]["type"], "INTERVAL",
            "{expression}"
        );
        assert_eq!(result.rows[0]["v"], expected, "{expression}");
    }
    assert_eq!(scalar(&engine, "DATE '2025-01-02' - 1"), "2025-01-01");
    let result = engine
        .query("p", "SELECT CAST(NULL AS INTERVAL) AS v", &json!({}))
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "INTERVAL");
    assert!(result.rows[0]["v"].is_null());
}

#[test]
fn timestamp_and_null_ordering_do_not_depend_on_host_defaults() {
    let engine = Engine::open(None).unwrap();
    assert_eq!(
        scalar(
            &engine,
            "CAST(TIMESTAMP '2025-01-01 00:00:00+00' AS STRING)"
        ),
        "2025-01-01 00:00:00+00"
    );
    let rows = engine.query("p", "SELECT x, ROW_NUMBER() OVER (ORDER BY x DESC) AS n FROM UNNEST([2, NULL, 1]) AS x ORDER BY x", &json!({})).unwrap().rows;
    assert_eq!(
        rows,
        [
            json!({"x":null,"n":3}),
            json!({"x":1,"n":2}),
            json!({"x":2,"n":1})
        ]
    );
}
