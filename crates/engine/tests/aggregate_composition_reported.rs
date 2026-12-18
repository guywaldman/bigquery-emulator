use bq_engine::Engine;
use serde_json::json;

#[test]
fn aggregate_results_compose_in_arithmetic() {
    let e = Engine::open(None).unwrap();
    for (sql, expected, typ) in [
        (
            "SELECT COUNTIF(x>1)+1 AS v FROM UNNEST([1,2,3]) x",
            json!(3),
            "INTEGER",
        ),
        (
            "SELECT COUNT(DISTINCT x)+1 AS v FROM UNNEST([1,1,2]) x",
            json!(3),
            "INTEGER",
        ),
        (
            "SELECT ANY_VALUE(x)+1 AS v FROM UNNEST([1]) x",
            json!(2),
            "INTEGER",
        ),
        (
            "SELECT MAX_BY(x,x)+1 AS v FROM UNNEST([1,2,3]) x",
            json!(4),
            "INTEGER",
        ),
        (
            "SELECT COVAR_SAMP(x,x*2)+1 AS v FROM UNNEST([1,2,3]) x",
            json!(3.0),
            "FLOAT",
        ),
        (
            "SELECT SUM(v) AS v FROM (SELECT VAR_POP(x) OVER() AS v FROM UNNEST([1.0,2.0,3.0]) x)",
            json!(2.0),
            "FLOAT",
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
        assert_eq!(r.schema["fields"][0]["type"], typ, "{sql}");
    }
}
