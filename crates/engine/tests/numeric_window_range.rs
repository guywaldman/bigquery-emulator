use bq_engine::Engine;
use serde_json::json;

#[test]
fn numeric_range_frames_keep_precision_at_both_limits() {
    let e = Engine::open(None).unwrap();
    let values = "UNNEST([NUMERIC '-99999999999999999999999999999.999999999', NUMERIC '0', NUMERIC '99999999999999999999999999999.999999998', NUMERIC '99999999999999999999999999999.999999999']) AS x";
    let width = "NUMERIC '99999999999999999999999999999.999999999'";
    for (direction, expected) in [("ASC", vec![1, 2, 2, 3]), ("DESC", vec![1, 2, 3, 2])] {
        let sql = format!(
            "SELECT COUNT(*) OVER (ORDER BY x {direction} RANGE BETWEEN {width} PRECEDING AND CURRENT ROW) AS n FROM {values} ORDER BY x {direction}"
        );
        let r = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(
            r.rows
                .iter()
                .map(|row| row["n"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }
    let r = e.query("p", "SELECT x, COUNT(*) OVER (ORDER BY x RANGE BETWEEN 1 PRECEDING AND CURRENT ROW) AS n FROM UNNEST([1,2,3]) x ORDER BY x", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"x":1,"n":1}),
            json!({"x":2,"n":2}),
            json!({"x":3,"n":2})
        ]
    );
    let r = e.query("p", "SELECT COUNT(*) OVER (ORDER BY x RANGE BETWEEN NUMERIC '0.000000001' PRECEDING AND CURRENT ROW) AS n FROM UNNEST([CAST(NULL AS NUMERIC), NUMERIC '0', NUMERIC '0.000000001', NUMERIC '0.000000001', NUMERIC '0.000000002']) AS x ORDER BY x", &json!({})).unwrap();
    assert_eq!(
        r.rows
            .iter()
            .map(|row| row["n"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 1, 3, 3, 3]
    );
    let config = json!({"queryParameters":[{"name":"n","parameterType":{"type":"NUMERIC"},"parameterValue":{"value":null}}]});
    let error = e.query("p", "SELECT SUM(x) OVER (ORDER BY x RANGE BETWEEN @n PRECEDING AND CURRENT ROW) FROM UNNEST([NUMERIC '1']) x", &config).err().unwrap();
    assert_eq!(
        error.to_string(),
        "The boundary offset value cannot be null"
    );
}
