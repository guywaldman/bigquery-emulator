use serde_json::json;
#[test]
fn aggregates_in_arithmetic() {
    let e = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT CAST(STDDEV_SAMP(x)*1000 AS INT64) AS v FROM UNNEST([1,3]) x",
            json!(1414),
        ),
        (
            "SELECT IF(ABS(STDDEV_SAMP(x)-SQRT(2))<0.000001,1,0) v FROM UNNEST([1,3]) x",
            json!(1),
        ),
        (
            "SELECT IF(ABS(CORR(x,x*2)-1)<0.000001,1,0) v FROM UNNEST([1,2,3]) x",
            json!(1),
        ),
        (
            "SELECT IF(ABS(CORR(x,-x)+1)<0.000001,1,0) v FROM UNNEST([1,2,3]) x",
            json!(1),
        ),
        (
            "SELECT IF(ABS(APPROX_COUNT_DISTINCT(x)-1000)<200,1,0) v FROM UNNEST(GENERATE_ARRAY(1,1000)) x",
            json!(1),
        ),
        ("SELECT ABS(SUM(x)-10) v FROM UNNEST([1,2,3]) x", json!(4)),
        (
            "SELECT CAST(STDDEV_SAMP(x)*1000 AS INT64) v FROM UNNEST([1,3]) x",
            json!(1414),
        ),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
    }
}

#[test]
fn projected_stddev_arithmetic() {
    let e = bq_engine::Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT STDDEV_SAMP(x)*1000 AS n FROM UNNEST([1,3]) x",
            &json!({}),
        )
        .unwrap();
    assert!((r.rows[0]["n"].as_f64().unwrap() - 1414.213562373095).abs() < 1e-9);
}
