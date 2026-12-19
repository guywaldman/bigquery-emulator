use serde_json::json;
#[test]
fn timestamp_to_date_uses_utc_by_default() {
    let e = bq_engine::Engine::open(None).unwrap();
    let q = "SELECT DATE(TIMESTAMP '2016-12-05 12:41:09') AS a, CAST(TIMESTAMP '2016-12-05 23:59:59-02' AS DATE) AS b, SAFE_CAST(TIMESTAMP '1969-12-31 23:59:59.999999+00' AS DATE) AS c, DATE(DATETIME '2024-02-29 01:02:03') AS d, SAFE_CAST('bad' AS DATE) AS bad";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":"2016-12-05","b":"2016-12-06","c":"1969-12-31","d":"2024-02-29","bad":null})
        ]
    );
    assert!(
        result.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "DATE")
    );
    let q = "SELECT DATE(t) AS d, COUNT(*) AS n FROM UNNEST([TIMESTAMP '2024-01-01 00:00:00+00', TIMESTAMP '2024-01-01 12:00:00+00', TIMESTAMP '2024-01-02 00:00:00+00']) t WHERE DATE(t) = DATE '2024-01-01' GROUP BY d";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"d":"2024-01-01","n":2})]
    );
    assert_eq!(
        e.query("p", "SELECT DATE(CAST(NULL AS TIMESTAMP)) AS d", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"d":null})]
    );
}
