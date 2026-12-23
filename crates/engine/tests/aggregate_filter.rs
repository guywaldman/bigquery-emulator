use serde_json::json;

#[test]
fn filtered_aggregates_and_windows() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT COUNT(* WHERE x > 1) AS v FROM UNNEST([0,1,2]) x",
            json!(1),
        ),
        (
            "SELECT SUM(1 / x WHERE x != 0) AS v FROM UNNEST([0,1,2]) x",
            json!(1.5),
        ),
        (
            "SELECT COUNT(DISTINCT x WHERE x > 0) AS v FROM UNNEST([0,1,1,2]) x",
            json!(2),
        ),
        (
            "SELECT SUM(x WHERE x > 1) OVER () AS v FROM UNNEST([1,2]) x LIMIT 1",
            json!(2),
        ),
        (
            "SELECT COUNT(* WHERE CAST(NULL AS BOOL)) AS v FROM UNNEST([1]) x",
            json!(0),
        ),
        (
            "SELECT SUM(1 / x WHERE false) AS v FROM UNNEST([0,1]) x",
            json!(null),
        ),
        (
            "SELECT SUM((SELECT 2 WHERE x > 0)) AS v FROM UNNEST([0,1]) x",
            json!(2),
        ),
        (
            "SELECT COUNT(* WHERE x > 0) AS v FROM UNNEST([0,1]) x WHERE x < 1",
            json!(0),
        ),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
    for sql in [
        "SELECT SUM(* WHERE true) FROM UNNEST([1])",
        "SELECT COUNT(DISTINCT * WHERE true) FROM UNNEST([1])",
        "SELECT COUNT(* WHERE 1) FROM UNNEST([1])",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let parameters = json!({"queryParameters":[
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"7"}},
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}
    ]});
    let result = engine
        .query("p", "SELECT SUM(? WHERE ? = 2) AS v", &parameters)
        .unwrap();
    assert_eq!(result.rows[0]["v"], json!(7));
}
