use bq_engine::Engine;
use serde_json::json;
#[test]
fn composed_aggregates_and_windows() {
    let e = Engine::open(None).unwrap();
    for (label, sql, typ, expected) in [
        (
            "REG: Aggregate arithmetic HAVING",
            "SELECT COUNT(*) FROM (\n SELECT MOD(x,2) k FROM UNNEST([1,2,3,4]) x\n GROUP BY k HAVING SUM(x)*2>10\n)",
            "INTEGER",
            "1",
        ),
        (
            "REG: Aggregate arithmetic ORDER BY",
            "SELECT k FROM UNNEST([\n STRUCT(\"a\" AS k,10 AS v),STRUCT(\"b\",42)\n])\nGROUP BY k ORDER BY SUM(v)*2 DESC LIMIT 1",
            "STRING",
            "b",
        ),
        (
            "REG: Aggregate SAFE_DIVIDE",
            "SELECT CAST(SAFE_DIVIDE(SUM(x),COUNT(*)) AS INT64)\n FROM UNNEST([1,2,3]) x",
            "INTEGER",
            "2",
        ),
        (
            "REG: CORR zero correlation",
            "SELECT IF(ABS(CORR(s.x,s.y))<1e-9,1,0)\n FROM UNNEST([\n STRUCT(1 AS x,1 AS y),\n STRUCT(2,2),STRUCT(3,2),STRUCT(4,1)\n ]) s",
            "INTEGER",
            "1",
        ),
        (
            "REG: Covariance ABS composition",
            "SELECT CAST(ABS(COVAR_POP(x,-x*2))*2 AS INT64)\n FROM UNNEST([1,2,3,4]) x",
            "INTEGER",
            "5",
        ),
        (
            "REG: Correlation pairwise NULL elimination",
            "SELECT IF(ABS(CORR(s.x,s.y)-1)<1e-9,1,0)\n FROM UNNEST([\n STRUCT(1 AS x,1 AS y),STRUCT(100,NULL),\n STRUCT(NULL,100),STRUCT(3,3)\n ]) s",
            "INTEGER",
            "1",
        ),
        (
            "REG: Rolling variance aggregation",
            "SELECT IF(ABS(SUM(v)-0.75)<1e-9,1,0)\n FROM (\n SELECT VAR_POP(x) OVER(\n ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW\n ) v FROM UNNEST([1,2,3,4]) x\n)",
            "INTEGER",
            "1",
        ),
        (
            "REG: Window arithmetic",
            "SELECT SUM(v) FROM (\n SELECT SUM(x) OVER()*2 v FROM UNNEST([1,2,3]) x\n)",
            "INTEGER",
            "36",
        ),
        (
            "REG: Window ABS",
            "SELECT SUM(v) FROM (\n SELECT ABS(SUM(x) OVER()) v FROM UNNEST([-1,-2,-3]) x\n)",
            "INTEGER",
            "18",
        ),
        (
            "REG: Window unary negation",
            "SELECT SUM(v) FROM (\n SELECT -SUM(x) OVER() v FROM UNNEST([1,2,3]) x\n)",
            "INTEGER",
            "-18",
        ),
        (
            "REG: Parenthesized window arithmetic",
            "SELECT SUM(v) FROM (\n SELECT (SUM(x) OVER()+1)*2 v FROM UNNEST([1,2,3]) x\n)",
            "INTEGER",
            "42",
        ),
        (
            "REG: GROUPING arithmetic",
            "SELECT SUM(v) FROM (\n SELECT GROUPING(a)*2+GROUPING(b) v\n FROM (SELECT 1 a,2 b) GROUP BY CUBE(a,b)\n)",
            "INTEGER",
            "6",
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        assert_eq!(r.schema["fields"][0]["type"], typ, "{label}");
        let value = r.rows[0].as_object().unwrap().values().next().unwrap();
        let value = value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string());
        assert_eq!(value, expected, "{label}");
    }
    for (sql, expected) in [
        ("SELECT -1 AS v", -1),
        ("SELECT 3-1 AS v", 2),
        ("SELECT -(2+3) AS v", -5),
        ("SELECT SUM(-x) AS v FROM UNNEST([1,2]) x", -3),
    ] {
        assert_eq!(
            e.query("p", sql, &json!({})).unwrap().rows[0]["v"],
            json!(expected)
        );
    }
}
