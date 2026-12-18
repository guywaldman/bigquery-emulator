use bq_engine::Engine;
use serde_json::json;
#[test]
fn group_by_all_then_window() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT x k, COUNT(*) AS n, ROW_NUMBER() OVER (ORDER BY x) AS rn FROM UNNEST([1,1,2]) x GROUP BY ALL ORDER BY x";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(r.rows[0], json!({"k":1,"n":2,"rn":1}));
    assert_eq!(r.rows[1], json!({"k":2,"n":1,"rn":2}));
}

#[test]
fn grouping_with_window_and_no_keys() {
    let e = Engine::open(None).unwrap();
    let sql =
        "SELECT COUNT(*) AS n, ROW_NUMBER() OVER () AS rn FROM UNNEST([1,2,3]) x GROUP BY ALL";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"n":3,"rn":1}));
}
