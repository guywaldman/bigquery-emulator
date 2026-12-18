use bq_engine::Engine;
use serde_json::json;

#[test]
fn dense_and_sparse_distances() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT EUCLIDEAN_DISTANCE([1.0,2.0],[3.0,4.0]) AS d, COSINE_DISTANCE([1.0,0.0],[0.0,1.0]) AS orthogonal, COSINE_DISTANCE([1.0,0.0],[-1.0,0.0]) AS opposite, EUCLIDEAN_DISTANCE([0.0,0.0],[0.0,0.0]) AS zero, EUCLIDEAN_DISTANCE([STRUCT('a' AS dimension,1.0 AS magnitude),STRUCT('b' AS dimension,2.0 AS magnitude)],[STRUCT('b' AS dimension,4.0 AS magnitude),STRUCT('a' AS dimension,3.0 AS magnitude)]) AS sparse", &json!({})).unwrap();
    let row = &result.rows[0];
    assert!((row["d"].as_f64().unwrap() - 8.0_f64.sqrt()).abs() < 1e-12);
    assert_eq!(row["orthogonal"], 1.0);
    assert_eq!(row["opposite"], 2.0);
    assert_eq!(row["zero"], 0.0);
    assert!((row["sparse"].as_f64().unwrap() - 8.0_f64.sqrt()).abs() < 1e-12);
    let result = engine.query("p", "SELECT EUCLIDEAN_DISTANCE([STRUCT(1 AS dimension,3.0 AS magnitude)],[STRUCT(2 AS dimension,4.0 AS magnitude)]) AS sparse, COSINE_DISTANCE([1.0,2.0],[2.0,4.0]) AS proportional, EUCLIDEAN_DISTANCE(CAST(NULL AS ARRAY<FLOAT64>), [1.0]) AS nil, EUCLIDEAN_DISTANCE(CAST([] AS ARRAY<FLOAT64>), CAST([] AS ARRAY<FLOAT64>)) AS empty", &json!({})).unwrap();
    assert_eq!(result.rows[0]["sparse"], 5.0);
    assert!(result.rows[0]["proportional"].as_f64().unwrap().abs() < 1e-12);
    assert!(result.rows[0]["nil"].is_null());
    assert_eq!(result.rows[0]["empty"], 0.0);
    let positional = engine
        .query(
            "p",
            "SELECT EUCLIDEAN_DISTANCE([STRUCT(1 AS d,3.0 AS m)],[STRUCT(2 AS d,4.0 AS m)]) AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(positional.rows[0]["v"], 5.0);
    let tuple = engine
        .query(
            "p",
            "SELECT EUCLIDEAN_DISTANCE([(1,3.0)],[(2,4.0)]) AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(tuple.rows[0]["v"], 5.0);
    let null = engine
        .query(
            "p",
            "SELECT EUCLIDEAN_DISTANCE(NULL,[1.0]) AS v",
            &json!({}),
        )
        .unwrap();
    assert!(null.rows[0]["v"].is_null());
    for sql in [
        "SELECT COSINE_DISTANCE([0.0],[1.0])",
        "SELECT EUCLIDEAN_DISTANCE([1.0],[1.0,2.0])",
        "SELECT EUCLIDEAN_DISTANCE([1.0,NULL],[1.0,2.0])",
        "SELECT EUCLIDEAN_DISTANCE([STRUCT(1 AS dimension,1.0 AS magnitude),STRUCT(1 AS dimension,2.0 AS magnitude)],[STRUCT(1 AS dimension,1.0 AS magnitude)])",
        "SELECT EUCLIDEAN_DISTANCE([STRUCT(CAST(NULL AS INT64) AS dimension,1.0 AS magnitude)],[STRUCT(1 AS dimension,1.0 AS magnitude)])",
        "SELECT EUCLIDEAN_DISTANCE([STRUCT(1 AS dimension,CAST(NULL AS FLOAT64) AS magnitude)],[STRUCT(1 AS dimension,1.0 AS magnitude)])",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn extreme_finite_distances_do_not_silently_overflow() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT COSINE_DISTANCE([1.79e308,1.79e308],[1.79e308,1.79e308]) AS c, SAFE.EUCLIDEAN_DISTANCE([1e308,1e308],[-1e308,-1e308]) AS safe", &json!({})).unwrap();
    assert!(result.rows[0]["c"].as_f64().unwrap().abs() < 1e-12);
    assert!(result.rows[0]["safe"].is_null());
    assert!(
        engine
            .query(
                "p",
                "SELECT EUCLIDEAN_DISTANCE([1e308,1e308],[-1e308,-1e308])",
                &json!({})
            )
            .is_err()
    );
}
