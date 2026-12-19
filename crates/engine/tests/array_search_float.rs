use serde_json::json;
#[test]
fn float_array_lambda_bounds_follow_literal_coercion() {
    let e = bq_engine::Engine::open(None).unwrap();
    for sql in [
        "SELECT ARRAY_OFFSETS(ARRAY<FLOAT>[1.1,2.2,3.3,4.4,5.5],e -> e BETWEEN 2.2 AND 4.4) AS v",
        "SELECT ARRAY_OFFSETS(ARRAY<DOUBLE>[1.1,2.2,3.3,4.4,5.5],e -> e BETWEEN 2.2 AND 4.4) AS v",
    ] {
        assert_eq!(
            e.query("p", sql, &json!({})).unwrap().rows,
            vec![json!({"v":[1,2,3]})]
        );
    }
    let sql = "SELECT ARRAY_OFFSETS([1,2,3],e -> e BETWEEN 1.5 AND 2.5) AS v";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":[1]})]
    );
    let sql =
        "SELECT ARRAY_OFFSET(ARRAY<FLOAT>[4.4],e -> e BETWEEN 0.0 AND CAST(4.4 AS FLOAT64)) AS v";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":null})]
    );
}
