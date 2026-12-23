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

#[test]
fn unsigned_range_frame_extremes() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS id, CAST(NULL AS UINT64) AS x UNION ALL SELECT 2, 0 UNION ALL SELECT 3, 1 UNION ALL SELECT 4, 3 UNION ALL SELECT 5, 18446744073709551613 UNION ALL SELECT 6, 18446744073709551614 UNION ALL SELECT 7, 18446744073709551615) SELECT id, TYPEOF(x) AS ty, CAST(x AS STRING) AS x, MIN(id) OVER w AS lo, MAX(id) OVER w AS hi FROM t WINDOW w AS (ORDER BY x RANGE BETWEEN UNBOUNDED PRECEDING AND 2 PRECEDING) ORDER BY id";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"id":1,"x":null,"ty":"UINT64","lo":1,"hi":1}),
            json!({"id":2,"x":"0","ty":"UINT64","lo":1,"hi":1}),
            json!({"id":3,"x":"1","ty":"UINT64","lo":1,"hi":1}),
            json!({"id":4,"x":"3","ty":"UINT64","lo":1,"hi":3}),
            json!({"id":5,"x":"18446744073709551613","ty":"UINT64","lo":1,"hi":4}),
            json!({"id":6,"x":"18446744073709551614","ty":"UINT64","lo":1,"hi":4}),
            json!({"id":7,"x":"18446744073709551615","ty":"UINT64","lo":1,"hi":5}),
        ]
    );
}

#[test]
fn hugeint_range_frame_boundaries() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT x, MIN(x) OVER (ORDER BY x RANGE BETWEEN UNBOUNDED PRECEDING AND 2 PRECEDING) AS lo, MAX(x) OVER (ORDER BY x RANGE BETWEEN UNBOUNDED PRECEDING AND 2 PRECEDING) AS hi FROM UNNEST([CAST(0 AS HUGEINT), CAST(1 AS HUGEINT), CAST(3 AS HUGEINT)]) x ORDER BY x";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"x":"0","lo":null,"hi":null}),
            json!({"x":"1","lo":null,"hi":null}),
            json!({"x":"3","lo":"0","hi":"1"})
        ]
    );
}
