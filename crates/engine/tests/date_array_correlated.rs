use bq_engine::Engine;
use serde_json::json;

#[test]
fn date_array_accepts_row_interval_and_typed_structs() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT GENERATE_DATE_ARRAY(start_day, end_day, INTERVAL days_step DAY) AS a FROM UNNEST(ARRAY<STRUCT<start_day DATE, end_day DATE, days_step INT64>> [('2020-03-01', '2020-03-10', 4), ('2020-03-11', '2020-03-20', 3)]) AS elem WITH OFFSET ORDER BY offset";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"a":["2020-03-01","2020-03-05","2020-03-09"]}),
            json!({"a":["2020-03-11","2020-03-14","2020-03-17","2020-03-20"]})
        ]
    );
}

#[test]
fn explicit_struct_alias_remains_available_with_offset() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT elem.a AS value, offset FROM UNNEST([STRUCT(42 AS a)]) AS elem WITH OFFSET";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"value":42,"offset":0})]
    );
}
