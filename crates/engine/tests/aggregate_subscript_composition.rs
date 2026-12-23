use bq_engine::Engine;
use serde_json::json;
#[test]
fn indexed_aggregate_values_compose_with_arithmetic() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ARRAY_AGG(x ORDER BY x)[OFFSET(0)] + 1 AS a, 10 - ARRAY_AGG(x ORDER BY x)[OFFSET(1)] AS b, ARRAY_AGG(STRUCT(STRUCT(x AS v) AS s) ORDER BY x)[OFFSET(0)].s.v * 3 AS c, ARRAY_AGG(x)[SAFE_OFFSET(99)] + 1 AS missing FROM UNNEST([2,1]) x";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":2,"b":8,"c":3,"missing":null})]);
    assert!(
        e.query(
            "p",
            "SELECT ARRAY_AGG(x)[OFFSET(99)] + 1 FROM UNNEST([1,2]) x",
            &json!({})
        )
        .is_err()
    );
}
