use serde_json::json;

#[test]
fn constructors_and_current_time() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT DATE(2025, 1, 2) AS d, TIME(12, 13, 14) AS t, DATETIME(2025, 1, 2, 12, 13, 14) AS dt, DATETIME(DATE '2025-01-02', TIME '12:13:14') AS joined, TIMESTAMP('2025-01-02 12:13:14+00') AS ts, DATE('2025-01-02') AS parsed, DATETIME('2025-01-02 12:13:14') AS parsed_dt", &json!({})).unwrap();
    let row = &result.rows[0];
    assert_eq!(row["d"], "2025-01-02");
    assert_eq!(row["t"], "12:13:14");
    assert_eq!(row["dt"], "2025-01-02T12:13:14");
    assert_eq!(row["joined"], row["dt"]);
    assert_eq!(row["parsed_dt"], row["dt"]);
    assert_eq!(row["parsed"], row["d"]);
    assert!(!row["ts"].is_null());
    let current = engine.query("p", "SELECT CURRENT_DATE() AS d, CURRENT_TIME() AS t, CURRENT_DATETIME() AS dt, CURRENT_TIMESTAMP() AS ts", &json!({})).unwrap();
    assert_eq!(
        current.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["DATE", "TIME", "DATETIME", "TIMESTAMP"]
    );
    assert!(
        current.rows[0]
            .as_object()
            .unwrap()
            .values()
            .all(|v| !v.is_null())
    );
    let alias = engine
        .query(
            "p",
            "SELECT 1 AS timestamp, 2 AS datetime, 3 AS date, 4 AS time",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        alias.rows[0],
        json!({"timestamp":1,"datetime":2,"date":3,"time":4})
    );
}
