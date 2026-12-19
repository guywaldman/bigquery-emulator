use serde_json::json;
#[test]
fn dot_and_manhattan_support_vectors_and_dense_arrays() {
    let e = bq_engine::Engine::open(None).unwrap();
    let q = "SELECT DOT_PRODUCT(ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3]),ENCODE_VECTOR(ARRAY<FLOAT>[4,5,6])) AS dot, MANHATTAN_DISTANCE([1,-2,3],[-4,5,-6]) AS dist, DOT_PRODUCT(ARRAY<FLOAT64>[],ARRAY<FLOAT64>[]) AS empty, SAFE.DOT_PRODUCT([1,2],[3]) AS bad, MANHATTAN_DISTANCE(CAST(NULL AS ARRAY<FLOAT64>),[1.0]) AS n";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"dot":32.0,"dist":21.0,"empty":0.0,"bad":null,"n":null})]
    );
    for q in [
        "SELECT DOT_PRODUCT([1,2],[3])",
        "SELECT MANHATTAN_DISTANCE([1,NULL],[3,4])",
        "SELECT DOT_PRODUCT([1e308],[1e308])",
        "SELECT DOT_PRODUCT(['1'],['2'])",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}
