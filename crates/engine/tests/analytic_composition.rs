use bq_engine::Engine;
use serde_json::json;

#[test]
fn aggregate_aliases_and_window_composition() {
    let engine = Engine::open(None).unwrap();
    let aggregate = engine
        .query(
            "p",
            "SELECT CONCAT('total=',CAST(SUM(x) AS STRING)) AS v FROM UNNEST([1,2,3]) x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(aggregate.rows[0]["v"], "total=6");
    let having = engine
        .query(
            "p",
            "SELECT MOD(x,2) k, COUNT(*) c FROM UNNEST([1,2,3]) x GROUP BY k HAVING c=2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(having.rows, vec![json!({"k":1,"c":2})]);
    let combined = engine.query("p", "SELECT MOD(x,2) AS k, SUM(x)+COUNT(*) AS total FROM UNNEST([1,2,3]) x GROUP BY k HAVING SUM(x)+COUNT(*) > 4 ORDER BY SUM(x)+COUNT(*)", &json!({})).unwrap();
    assert_eq!(combined.rows, vec![json!({"k":1,"total":6})]);
    let qualify = engine
        .query(
            "p",
            "SELECT x, ROW_NUMBER() OVER(ORDER BY x DESC) rn FROM UNNEST([1,2,3]) x QUALIFY rn=2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(qualify.rows, vec![json!({"x":2,"rn":2})]);
    let window = engine.query("p", "SELECT x, x - ROW_NUMBER() OVER(ORDER BY x) AS delta, 100*x/SUM(x) OVER() AS pct FROM UNNEST([1,2,3]) x ORDER BY x", &json!({})).unwrap();
    assert_eq!(window.rows.len(), 3);
    assert!(window.rows.iter().all(|r| r["delta"] == 0));
    let variants = engine.query("p", "SELECT x, ROW_NUMBER() OVER(ORDER BY x) - x AS a, ROW_NUMBER() OVER(ORDER BY x) - ROW_NUMBER() OVER(ORDER BY x) AS b, ABS(x - ROW_NUMBER() OVER(ORDER BY x)) AS c, CAST(x - ROW_NUMBER() OVER(ORDER BY x) AS INT64) AS d, SAFE_DIVIDE(x - ROW_NUMBER() OVER(ORDER BY x), 1) AS e, x - LAG(x) OVER(ORDER BY x) AS lagged FROM UNNEST([1,2,3]) x ORDER BY x", &json!({})).unwrap();
    assert_eq!(variants.rows[0]["lagged"], json!(null));
    assert_eq!(variants.rows[1]["lagged"], 1);
    for row in &variants.rows {
        for name in ["a", "b", "c", "d"] {
            assert_eq!(row[name], 0, "{name}");
        }
    }
    let parenthesized = engine.query("p", "SELECT x, -(x - ROW_NUMBER() OVER(ORDER BY x)) AS neg, (x - ROW_NUMBER() OVER(ORDER BY x)) + 2 AS p, CASE WHEN x > 1 THEN x - LAG(x) OVER(ORDER BY x) ELSE 0 END AS c FROM UNNEST([1,2,3]) x ORDER BY x", &json!({})).unwrap();
    for row in &parenthesized.rows {
        assert_eq!(row["neg"], 0);
        assert_eq!(row["p"], 2);
    }
    assert_eq!(parenthesized.rows[1]["c"], 1);
    let binary = engine
        .query(
            "p",
            "SELECT 5 - (x - ROW_NUMBER() OVER(ORDER BY x)) AS v FROM UNNEST([1,2]) x ORDER BY x",
            &json!({}),
        )
        .unwrap();
    assert!(binary.rows.iter().all(|r| r["v"] == 5));
}
