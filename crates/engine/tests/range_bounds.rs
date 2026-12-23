use bq_engine::Engine;
use serde_json::json;

#[test]
fn unbounded_checks_distinguish_null_ranges() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT RANGE_IS_START_UNBOUNDED(RANGE<DATE> '[UNBOUNDED, 2020-01-01)') AS a, RANGE_IS_END_UNBOUNDED(RANGE<DATE> '[UNBOUNDED, 2020-01-01)') AS b, RANGE_IS_END_UNBOUNDED(RANGE<TIMESTAMP> '[2020-01-01 00:00:00+00, UNBOUNDED)') AS c, RANGE_IS_START_UNBOUNDED(CAST(NULL AS RANGE<DATE>)) AS d, ARRAY_TRANSFORM([STRUCT(RANGE<DATE> '[2020-01-01, UNBOUNDED)' AS r)], e -> RANGE_IS_END_UNBOUNDED(e.r)) AS v", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":true,"b":false,"c":true,"d":null,"v":[true]})]
    );
}
