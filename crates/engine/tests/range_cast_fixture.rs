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
