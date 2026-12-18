use bq_engine::Engine;
use serde_json::json;
#[test]
fn integer_range_frame_saturates_at_extremes() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT x, COUNT(*) OVER (ORDER BY x RANGE BETWEEN 2 PRECEDING AND 2 FOLLOWING) AS n FROM UNNEST([-9223372036854775808, -9223372036854775807, 9223372036854775807]) x ORDER BY x";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        r.rows
            .iter()
            .map(|v| v["n"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![2, 2, 1]
    );
}

#[test]
fn named_window_and_noninteger_keys_are_preserved() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT x, COUNT(*) OVER w AS n FROM UNNEST([-9223372036854775808, -9223372036854775807, 5]) x WINDOW w AS (ORDER BY x DESC RANGE BETWEEN 2 PRECEDING AND CURRENT ROW) ORDER BY x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows
            .iter()
            .map(|v| v["n"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![2, 1, 1]
    );
    let sql = "SELECT x, COUNT(*) OVER (ORDER BY x RANGE BETWEEN 0.5 PRECEDING AND CURRENT ROW) AS n FROM UNNEST([0.1,0.4,1.0]) x ORDER BY x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows
            .iter()
            .map(|v| v["n"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 2, 1]
    );
    let sql = "SELECT x, COUNT(*) OVER (ORDER BY x RANGE BETWEEN NUMERIC '0.5' PRECEDING AND CURRENT ROW) AS n FROM UNNEST([NUMERIC '0.1', NUMERIC '0.4', NUMERIC '1.0']) x ORDER BY x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows
            .iter()
            .map(|v| v["n"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 2, 1]
    );
}
