use bq_engine::Engine;
use serde_json::json;

#[test]
fn additional_calendar_functions() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ADD_MONTHS(DATE '2025-02-28',1) AS a, ADD_MONTHS(DATETIME '2025-01-31 12:34:56',1) AS b, NEXT_DAY(DATE '2025-10-09','Thu') AS c, MONTHS_BETWEEN(DATE '2025-03-14', DATE '2025-02-13') AS d, MONTHS_BETWEEN(DATETIME '2025-11-30', DATETIME '2024-10-31 12:34:56') AS m, ADD_MONTHS(CAST(NULL AS DATE),1) AS n", &json!({})).unwrap();
    assert_eq!(r.rows[0]["a"], json!("2025-03-31"));
    assert_eq!(r.rows[0]["b"], json!("2025-02-28T12:34:56"));
    assert_eq!(r.rows[0]["c"], json!("2025-10-16"));
    assert!((r.rows[0]["d"].as_f64().unwrap() - 1.032258064516129).abs() < 1e-12);
    assert_eq!(r.rows[0]["m"], json!(13.0));
    assert!(r.rows[0]["n"].is_null());
    for sql in [
        "SELECT ADD_MONTHS(DATE '9999-12-25', 1)",
        "SELECT NEXT_DAY(DATE '9999-12-31', 'Mon')",
        "SELECT NEXT_DAY(DATE '2025-01-01', 'Moonday')",
        "SELECT ADD_MONTHS(x, 1) FROM UNNEST(['2025-01-01']) x",
        "SELECT NEXT_DAY(x, 'Mon') FROM UNNEST(['2025-01-01']) x",
        "SELECT MONTHS_BETWEEN(x, DATE '2025-01-01') FROM UNNEST(['2025-02-01']) x",
        "SELECT ADD_MONTHS(TIMESTAMP '2025-01-01 00:00:00+00', 1)",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err());
    }
}
