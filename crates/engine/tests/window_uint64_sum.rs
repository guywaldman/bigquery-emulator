use bq_engine::Engine;
use serde_json::json;

#[test]
fn unsigned_window_sum_retains_type_and_checks_overflow() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT x, SUM(CAST(x AS UINT64)) OVER (ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s, TYPEOF(SUM(CAST(x AS UINT64)) OVER ()) AS t FROM UNNEST([1,2,3]) x ORDER BY x";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"x":1,"s":1,"t":"UINT64"}),
            json!({"x":2,"s":3,"t":"UINT64"}),
            json!({"x":3,"s":5,"t":"UINT64"})
        ]
    );
    let overflow = "SELECT SUM(x) OVER () FROM UNNEST([CAST('18446744073709551615' AS UINT64), CAST(1 AS UINT64)]) x";
    assert!(engine.query("p", overflow, &json!({})).is_err());
    let types = engine.query("p", "SELECT TYPEOF(CAST(1 AS UINT32)) AS a, TYPEOF(ARRAY<UINT64>[1, 2]) AS b, TYPEOF(CAST(1 AS INT64)) AS c, TYPEOF(SUM(CAST(x AS UINT32)) OVER ()) AS d FROM UNNEST([1]) x", &json!({})).unwrap();
    assert_eq!(
        types.rows,
        vec![json!({"a":"UINT32","b":"ARRAY<UINT64>","c":"INT64","d":"UINT64"})]
    );
    let grouped = engine.query("p", "SELECT TYPEOF(SUM(CAST(x AS UINT32))) AS a, TYPEOF(SUM(DISTINCT CAST(x AS UINT32))) AS b FROM UNNEST([1,1,2]) x", &json!({})).unwrap();
    assert_eq!(grouped.rows, vec![json!({"a":"UINT64","b":"UINT64"})]);
}
