use bq_engine::Engine;
use serde_json::json;

#[test]
fn vector_encoding_validates_and_preserves_float32_values() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT VECTOR_DIMENSION_COUNT(ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3])) AS n, VECTOR_ENCODING(ENCODE_VECTOR(ARRAY<FLOAT>[1,2])) AS encoding, TYPEOF(ENCODE_VECTOR(ARRAY<FLOAT>[1,2])) AS typ", &json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"n":3,"encoding":"FLOAT32","typ":"VECTOR"})
    );
    let r = e
        .query(
            "p",
            "SELECT DECODE_VECTOR(ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3])) AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0], json!({"v":[1,2,3]}));
    assert_eq!(r.schema["fields"][0]["type"], "FLOAT");
    let r = e.query("p", "SELECT VECTOR_DIMENSION_COUNT(CAST(NULL AS VECTOR)) AS n, TYPEOF(CAST(NULL AS VECTOR)) AS typ", &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"n":null,"typ":"VECTOR"}));
    assert!(
        e.query(
            "p",
            "SELECT ENCODE_VECTOR(ARRAY<FLOAT>[1,NULL])",
            &json!({})
        )
        .is_err()
    );
    let error = e
        .query(
            "p",
            "SELECT ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3], 2)",
            &json!({}),
        )
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "Input ARRAY does not have a matching array_length (3) with the dims (2)"
    );
    let error = e
        .query(
            "p",
            "SELECT CAST(ENCODE_VECTOR(ARRAY<FLOAT>[1,2]) AS VECTOR(3))",
            &json!({}),
        )
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "VECTOR(3) has dims 3 but got a vector with dims 2"
    );
    let r = e
        .query(
            "p",
            "SELECT VECTOR_DIMENSION_COUNT(SAFE.ENCODE_VECTOR(ARRAY<FLOAT>[1,NULL])) AS n",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows[0]["n"].is_null());
    let r = e.query("p", "SELECT SAFE.COSINE_DISTANCE(ENCODE_VECTOR(ARRAY<FLOAT>[1,2]), ENCODE_VECTOR(ARRAY<FLOAT>[0,0])) AS a, SAFE.EUCLIDEAN_DISTANCE(ENCODE_VECTOR(ARRAY<FLOAT>[1]), ENCODE_VECTOR(ARRAY<FLOAT>[1,2])) AS b, SAFE.EUCLIDEAN_DISTANCE([1.0,2.0],[1.0]) AS c", &json!({})).unwrap();
    assert_eq!(r.rows[0], json!({"a":null,"b":null,"c":null}));
    let r = e.query("p", "SELECT SAFE.EUCLIDEAN_DISTANCE([1.0], a) AS v FROM UNNEST([STRUCT(1 AS id, [1.0] AS a), STRUCT(2 AS id, [1.0,2.0] AS a)]) ORDER BY id", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":0.0}), json!({"v":null})]);
    assert!(e.query("p", "SELECT SAFE.COSINE_DISTANCE(ENCODE_VECTOR(ARRAY<FLOAT>[1,NULL]), ENCODE_VECTOR(ARRAY<FLOAT>[1,2]))", &json!({})).is_err());
}
