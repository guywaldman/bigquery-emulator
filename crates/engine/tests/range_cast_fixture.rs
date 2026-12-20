use bq_engine::Engine;
use serde_json::json;
#[test]
fn typed_null_range_casts() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(NULL AS RANGE<DATE>) AS d, CAST(NULL AS RANGE<TIMESTAMP>) AS t, CAST(NULL AS RANGE<DATETIME>) AS dt";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows[0]["d"], json!(null));
    assert_eq!(r.rows[0]["t"], json!(null));
    assert_eq!(r.rows[0]["dt"], json!(null));
}

#[test]
fn datetime_range_ctas_preserves_element_type() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let sql = "CREATE TABLE d.t AS SELECT RANGE<DATETIME> '[UNBOUNDED, UNBOUNDED)' AS r UNION ALL SELECT RANGE<DATETIME> '[2020-01-01 12:00:00, 2020-12-31 14:00:00)' UNION ALL SELECT CAST(NULL AS RANGE<DATETIME>)";
    e.query("p", sql, &json!({})).unwrap();
    let r = e.query("p", "SELECT r FROM d.t", &json!({})).unwrap();
    assert_eq!(
        r.schema["fields"][0]["rangeElementType"]["type"],
        "DATETIME"
    );
}

#[test]
fn arrays_of_ranges_preserve_type_and_null() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_LENGTH(CAST(NULL AS ARRAY<RANGE<DATE>>)) AS n, ARRAY_LENGTH(ARRAY<RANGE<DATETIME>>[]) AS z, ARRAY_LENGTH(ARRAY<RANGE<TIMESTAMP>>[RANGE<TIMESTAMP> '[2020-01-01, 2021-01-01)']) AS one";
    let result = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(result.rows[0], json!({"n":null,"z":0,"one":1}));
}

#[test]
fn declared_range_columns_and_ctas_preserve_element_type() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for (table, typ, value) in [
        ("dates", "DATE", "2024-01-01"),
        ("datetimes", "DATETIME", "2024-01-01 12:00:00"),
        ("timestamps", "TIMESTAMP", "2024-01-01 12:00:00+00"),
    ] {
        let sql = format!(
            "CREATE TABLE d.{table} (id INT64, r RANGE<{typ}>) AS SELECT 1, RANGE<{typ}> '[{value}, UNBOUNDED)'"
        );
        e.query("p", &sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
        let result = e
            .query(
                "p",
                &format!("SELECT id, RANGE_START(r) AS s, RANGE_END(r) AS e, r FROM d.{table}"),
                &json!({}),
            )
            .unwrap();
        assert_eq!(result.schema["fields"][3]["rangeElementType"]["type"], typ);
        assert_eq!(result.rows[0]["id"], 1);
        assert!(!result.rows[0]["s"].is_null());
        assert!(result.rows[0]["e"].is_null());
    }
    e.query("p", "CREATE TABLE d.empty (r RANGE<DATE>)", &json!({}))
        .unwrap();
    assert_eq!(
        e.get_table("p", "d", "empty").unwrap()["schema"]["fields"][0]["rangeElementType"]["type"],
        "DATE"
    );
}

#[test]
fn null_range_endpoints_keep_element_type() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT RANGE_START(CAST(NULL AS RANGE<DATE>)) AS d, RANGE_END(CAST(NULL AS RANGE<DATETIME>)) AS dt, RANGE_START(CAST(NULL AS RANGE<TIMESTAMP>)) AS ts, TYPEOF(RANGE_START(CAST(NULL AS RANGE<DATE>))) AS td, TYPEOF(RANGE_END(CAST(NULL AS RANGE<DATETIME>))) AS tdt, TYPEOF(RANGE_START(CAST(NULL AS RANGE<TIMESTAMP>))) AS tts, RANGE_START(NULL) AS n";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"d":null,"dt":null,"ts":null,"td":"DATE","tdt":"DATETIME","tts":"TIMESTAMP","n":null})
        ]
    );
    let types: Vec<_> = result.schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "DATE",
            "DATETIME",
            "TIMESTAMP",
            "STRING",
            "STRING",
            "STRING",
            "INTEGER"
        ]
    );
    let result = e.query("p", "SELECT RANGE_START(r) AS a, RANGE_END(r) AS b FROM UNNEST([CAST(NULL AS RANGE<DATE>), RANGE<DATE> '[2024-01-01, UNBOUNDED)']) r", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":null,"b":null}),
            json!({"a":"2024-01-01","b":null})
        ]
    );
    assert_eq!(result.schema["fields"][0]["type"], "DATE");
    assert_eq!(result.schema["fields"][1]["type"], "DATE");
}
