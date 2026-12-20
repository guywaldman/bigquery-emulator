use bq_engine::Engine;
use serde_json::json;

#[test]
fn timestamp_array_rejects_zero_step() {
    let engine = Engine::open(None).unwrap();
    let template = "SELECT GENERATE_TIMESTAMP_ARRAY(TIMESTAMP '2024-01-01 00:00:00+00', TIMESTAMP '2024-01-01 02:00:00+00', INTERVAL @step HOUR) AS v";
    for step in ["0", "1", "-1"] {
        let config = json!({"queryParameters":[{"name":"step","parameterType":{"type":"INT64"},"parameterValue":{"value":step}}]});
        let result = engine.query("p", template, &config);
        if step == "0" {
            assert_eq!(
                result.err().unwrap().to_string(),
                "Sequence step cannot be 0"
            );
        } else {
            let result = result.unwrap();
            assert_eq!(result.schema["fields"][0]["type"], "TIMESTAMP");
            assert_eq!(
                result.rows[0]["v"].as_array().unwrap().len(),
                if step == "1" { 3 } else { 0 }
            );
        }
    }
    assert_eq!(engine.query("p", "SELECT GENERATE_TIMESTAMP_ARRAY(TIMESTAMP '2024-01-01 00:00:00+00', CAST(NULL AS TIMESTAMP), INTERVAL 1 HOUR) IS NULL AS missing", &json!({})).unwrap().rows, vec![json!({"missing":true})]);
    assert_eq!(engine.query("p", "SELECT GENERATE_TIMESTAMP_ARRAY('2024-01-01 00:00:00+00', NULL, INTERVAL 1 HOUR) IS NULL AS missing", &json!({})).unwrap().rows, vec![json!({"missing":true})]);
    assert_eq!(engine.query("p", "SELECT GENERATE_TIMESTAMP_ARRAY('2024-01-01 00:00:00+00', '2024-01-01 02:00:00+00', INTERVAL 0 HOUR)", &json!({})).err().unwrap().to_string(), "Sequence step cannot be 0");
}

#[test]
fn date_array_rejects_zero_step() {
    let engine = Engine::open(None).unwrap();
    for step in ["0", "@step"] {
        let sql =
            format!("SELECT GENERATE_DATE_ARRAY('2016-01-01', '2017-01-01', INTERVAL {step} DAY)");
        let config = json!({"parameterMode":"NAMED", "queryParameters":[{"name":"step","parameterType":{"type":"INT64"},"parameterValue":{"value":"0"}}]});
        assert!(engine.query("p", &sql, &config).is_err());
    }
    let sql = "SELECT GENERATE_DATE_ARRAY('2016-01-03', '2016-01-01', INTERVAL @step DAY) AS dates";
    let config = json!({"parameterMode":"NAMED", "queryParameters":[{"name":"step","parameterType":{"type":"INT64"},"parameterValue":{"value":"-1"}}]});
    assert_eq!(
        engine.query("p", sql, &config).unwrap().rows,
        vec![json!({"dates":["2016-01-03", "2016-01-02", "2016-01-01"]})]
    );
    let sql = "SELECT GENERATE_DATE_ARRAY('2016-01-03', '2016-01-01', INTERVAL ? DAY) AS dates";
    let config = json!({"parameterMode":"POSITIONAL", "queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"-1"}}]});
    assert_eq!(
        engine.query("p", sql, &config).unwrap().rows,
        vec![json!({"dates":["2016-01-03", "2016-01-02", "2016-01-01"]})]
    );
    assert_eq!(
        engine
            .query(
                "p",
                "SELECT GENERATE_DATE_ARRAY('2016-01-01', NULL) IS NULL AS missing",
                &json!({})
            )
            .unwrap()
            .rows,
        vec![json!({"missing": true})]
    );
}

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
