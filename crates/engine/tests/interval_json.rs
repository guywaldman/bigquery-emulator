use bq_engine::Engine;
use serde_json::json;

#[test]
fn nested_intervals_use_google_sql_text() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT [INTERVAL 1 DAY, INTERVAL -2 HOUR, CAST(NULL AS INTERVAL)] AS a, STRUCT(INTERVAL 14 MONTH AS i, [INTERVAL '1.123456' SECOND] AS xs) AS s", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":["0-0 1 0:0:0","0-0 0 -2:0:0",null],"s":{"i":"1-2 0 0:0:0","xs":["0-0 0 0:0:1.123456"]}})
        ]
    );
}

#[test]
fn interval_division_truncates_to_microseconds() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT INTERVAL '0.000008' SECOND / 3 AS a, INTERVAL '0.000008' SECOND / -3 AS b, INTERVAL 1 MONTH / 12 AS c, CAST(INTERVAL '-1-2 -3 -4:5:6.789' YEAR TO SECOND AS STRING) AS s";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":"0-0 0 0:0:0.000002","b":"0-0 0 -0:0:0.000002","c":"0-0 2 12:0:0","s":"-1-2 -3 -4:5:6.789"})
        ]
    );
    assert!(
        e.query("p", "SELECT INTERVAL 1 SECOND / 0", &json!({}))
            .is_err()
    );
}

#[test]
fn interval_division_handles_vectors_and_nulls() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT v / n AS q FROM UNNEST([STRUCT(INTERVAL 1 MONTH AS v, 2 AS n), STRUCT(INTERVAL -1 MONTH AS v, 2 AS n), STRUCT(CAST(NULL AS INTERVAL) AS v, 2 AS n), STRUCT(INTERVAL 1 DAY AS v, CAST(NULL AS INT64) AS n)]) ORDER BY q";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"q":null}),
            json!({"q":null}),
            json!({"q":"0-0 -15 0:0:0"}),
            json!({"q":"0-0 15 0:0:0"})
        ]
    );
}
