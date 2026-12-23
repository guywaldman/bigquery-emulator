use bq_engine::Engine;
use serde_json::json;

#[test]
fn grouping_uses_select_alias_before_input_name() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT MOD(x,2) AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x GROUP BY x",
        "SELECT MOD(x,2) AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x GROUP BY x ORDER BY x",
        "SELECT MOD(x,2) x,COUNT(*) n FROM UNNEST([1,2,3,4]) x GROUP BY x",
        "SELECT MOD(x,2) AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x WHERE x > 0 GROUP BY x",
        "SELECT x%2 AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x GROUP BY x ORDER BY x DESC",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows.len(), 2, "{sql}");
        assert!(
            r.rows.contains(&json!({"x":0,"n":2})),
            "{sql}: {:?}",
            r.rows
        );
        assert!(
            r.rows.contains(&json!({"x":1,"n":2})),
            "{sql}: {:?}",
            r.rows
        );
        assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    }
    let r = e
        .query(
            "p",
            "SELECT x+1 AS x, ROW_NUMBER() OVER(ORDER BY x) rn FROM UNNEST([1,2,3]) x QUALIFY x=2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":2,"rn":1})]);
    let r = e
        .query(
            "p",
            "SELECT MOD(x,2) AS k,COUNT(*) n FROM UNNEST([1,2,3]) x GROUP BY k HAVING n=2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"k":1,"n":2})]);
    let r = e
        .query(
            "p",
            "SELECT x,COUNT(*) n FROM UNNEST([1,1,2]) x GROUP BY 1 ORDER BY 1",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":1,"n":2}), json!({"x":2,"n":1})]);
    let r = e.query("p", "SELECT MOD(x,?) AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x GROUP BY x ORDER BY x", &json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]})).unwrap();
    assert_eq!(r.rows.len(), 2);
    assert!(r.rows.contains(&json!({"x":0,"n":2})));
    assert!(r.rows.contains(&json!({"x":1,"n":2})));
    let r = e.query("p", "SELECT t.x+1 AS x,ROW_NUMBER() OVER(ORDER BY t.x) rn FROM (SELECT 1 AS x UNION ALL SELECT 2 AS x) t QUALIFY t.x=2", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"x":3,"rn":2})]);
    let r = e.query("p", "SELECT -x AS x,COUNT(*) n FROM UNNEST([CAST('NaN' AS FLOAT64),1.0,2.0]) x GROUP BY x ORDER BY x", &json!({})).unwrap();
    assert_eq!(r.rows[1]["x"], -2.0);
    assert_eq!(r.rows[2]["x"], -1.0);
    let r = e.query("p", "SELECT x AS orig,ROW_NUMBER() OVER(ORDER BY x DESC) AS x FROM UNNEST([10,20,30]) x QUALIFY x=2", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"orig":20,"x":2})]);
    let r = e
        .query(
            "p",
            "SELECT COUNT(*) AS x FROM UNNEST([1,1,2]) x HAVING x=3",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":3})]);
    let r = e
        .query(
            "p",
            "SELECT MOD(x,2) AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x GROUP BY x HAVING x=0",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":0,"n":2})]);
    let r = e
        .query(
            "p",
            "SELECT MOD(x,2) k,COUNT(*) x FROM UNNEST([1,2,3]) x GROUP BY k HAVING x=2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"k":1,"x":2})]);
    let r = e.query("p", "SELECT MOD(t.x,2) AS x,COUNT(*) n FROM (SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4) t GROUP BY t.x", &json!({})).unwrap();
    assert_eq!(r.rows.len(), 4);
    assert!(r.rows.iter().all(|row| row["n"] == 1));
    let r = e
        .query(
            "p",
            "SELECT MOD(x,2) AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x WHERE x>2 GROUP BY x",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows.len(), 2);
    assert!(r.rows.iter().all(|row| row["n"] == 1));
    let r = e.query("p", "SELECT t.x AS orig,ROW_NUMBER() OVER(ORDER BY t.x DESC) AS x FROM (SELECT 10 AS x UNION ALL SELECT 20 UNION ALL SELECT 30) t QUALIFY x=2 ORDER BY orig", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"orig":20,"x":2})]);
}
