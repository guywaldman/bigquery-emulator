use bq_engine::Engine;
use serde_json::json;
#[test]
fn range_unbounded_order() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE d.t AS SELECT 1 id, RANGE<DATE> '[UNBOUNDED, 2020-01-01)' r UNION ALL SELECT 2, RANGE<DATE> '[2020-01-01, UNBOUNDED)' UNION ALL SELECT 3, RANGE<DATE> '[2020-01-01, 2020-02-01)' UNION ALL SELECT 4, CAST(NULL AS RANGE<DATE>)", &json!({})).unwrap();
    for (direction, expected) in [
        ("ASC", vec![4, 1, 3, 2]),
        ("DESC", vec![2, 3, 1, 4]),
        ("ASC NULLS LAST", vec![1, 3, 2, 4]),
        ("DESC NULLS FIRST", vec![4, 2, 3, 1]),
    ] {
        let sql = format!("SELECT r, id FROM d.t ORDER BY r {direction}");
        let r = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(
            r.rows
                .iter()
                .map(|v| v["id"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn range_comparison_and_aggregates() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT RANGE<DATE> '[UNBOUNDED, 2020-01-01)' < RANGE<DATE> '[2020-01-01, UNBOUNDED)' AS a, RANGE<DATE> '[2020-01-01, 2020-02-01)' < RANGE<DATE> '[2020-01-01, UNBOUNDED)' AS b, CAST(NULL AS RANGE<DATE>) < RANGE<DATE> '[UNBOUNDED, UNBOUNDED)' AS c";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"a":true,"b":true,"c":null}));
    let sql = "SELECT MIN(r) AS lo, MAX(r) AS hi FROM (SELECT RANGE<DATE> '[UNBOUNDED, 2020-01-01)' r UNION ALL SELECT RANGE<DATE> '[2020-01-01, UNBOUNDED)' UNION ALL SELECT CAST(NULL AS RANGE<DATE>))";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0]["lo"]["__bq_range_start"], json!(null));
    assert_eq!(r.rows[0]["hi"]["__bq_range_end"], json!(null));
    assert_eq!(r.schema["fields"][0]["type"], "RANGE");
}
