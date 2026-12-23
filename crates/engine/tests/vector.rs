use bq_engine::Engine;
use serde_json::json;

#[test]
fn typed_vector_array_elements_keep_vector_values() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT VECTOR_DIMENSION_COUNT((ARRAY<VECTOR>[ENCODE_VECTOR(ARRAY<FLOAT>[1,2])])[OFFSET(0)]) AS n", &json!({})).unwrap();
    assert_eq!(result.rows[0], json!({"n": 2}));
    assert!(e.query("p", "SELECT ARRAY<VECTOR>[1]", &json!({})).is_err());
    let null = e
        .query(
            "p",
            "SELECT STRUCT(CAST(NULL AS VECTOR) AS v).v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(null.schema["fields"][0]["name"], "v");
    assert!(null.rows[0]["v"].is_null());
    let expression = e
        .query(
            "p",
            "SELECT STRUCT(1 AS x).x + STRUCT(2 AS y).y",
            &json!({}),
        )
        .unwrap();
    assert_eq!(expression.schema["fields"][0]["name"], "f0_");
    for (sql, name) in [
        ("SELECT STRUCT(1 AS v).v AS explicit_name", "explicit_name"),
        ("SELECT s.v FROM (SELECT STRUCT(1 AS v) AS s)", "v"),
        ("SELECT STRUCT(1 AS `a b`).`a b`", "a b"),
    ] {
        let result = e.query("p", sql, &json!({})).unwrap();
        assert_eq!(result.schema["fields"][0]["name"], name);
    }
}

#[test]
fn persistent_vector_dimensions_validate_writes() {
    let e = Engine::open(None).unwrap();
    e.query("p", "CREATE SCHEMA d", &json!({})).unwrap();
    let cfg = json!({"defaultDataset":{"projectId":"p","datasetId":"d"}});
    e.query("p", "CREATE TABLE plain(x INT64)", &cfg).unwrap();
    e.query("p", "INSERT INTO plain VALUES (7)", &cfg).unwrap();
    assert_eq!(
        e.query("p", "SELECT x FROM plain", &cfg).unwrap().rows[0],
        json!({"x":7})
    );
    e.query(
        "p",
        "CREATE TABLE from_function(x INT64) AS SELECT x FROM UNNEST([1,2]) x",
        &cfg,
    )
    .unwrap();
    assert_eq!(
        e.query("p", "SELECT COUNT(*) AS n FROM from_function", &cfg)
            .unwrap()
            .rows[0],
        json!({"n":2})
    );
    let vector = "ENCODE_VECTOR(ARRAY<FLOAT>[1.0,2.0])";
    let wrong = "ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3])";
    e.query("p", "CREATE TABLE VectorDmlTable(id INT64, v VECTOR(2)) AS SELECT 1 AS id, ENCODE_VECTOR(ARRAY<FLOAT>[1.0, 2.0]) AS v", &cfg).unwrap();
    e.query(
        "p",
        &format!("CREATE TABLE t (id INT64, v VECTOR(2)) AS SELECT 1 AS id, {vector} AS v"),
        &cfg,
    )
    .unwrap();
    assert!(
        e.query("p", &format!("INSERT INTO t VALUES (2, {wrong})"), &cfg)
            .is_err()
    );
    assert!(
        e.query("p", &format!("UPDATE t SET v={wrong} WHERE id=1"), &cfg)
            .is_err()
    );
    assert!(
        e.query(
            "p",
            &format!("CREATE TABLE bad (id INT64, v VECTOR(2)) AS SELECT 1, {wrong}"),
            &cfg
        )
        .is_err()
    );
    e.query("p", &format!("INSERT INTO t VALUES (2, {vector})"), &cfg)
        .unwrap();
    e.query("p", &format!("UPDATE t SET v={vector} WHERE id=2"), &cfg)
        .unwrap();
    let rows = e
        .query(
            "p",
            "SELECT id, VECTOR_DIMENSION_COUNT(v) AS n, TYPEOF(v) AS t FROM t",
            &cfg,
        )
        .unwrap()
        .rows;
    assert_eq!(
        rows,
        vec![
            json!({"id":1,"n":2,"t":"VECTOR"}),
            json!({"id":2,"n":2,"t":"VECTOR"})
        ]
    );
    let raw = e.query("p", "SELECT v FROM t LIMIT 1", &cfg).unwrap();
    assert_eq!(raw.schema["fields"][0]["fields"][0]["type"], "FLOAT");
    assert_eq!(raw.schema["fields"][0]["fields"][0]["mode"], "REPEATED");
    assert_eq!(raw.rows[0]["v"]["__bq_vector"], json!([1, 2]));
    let nested =
        format!("CREATE TABLE nested (v ARRAY<VECTOR(2)>) AS SELECT ARRAY<VECTOR>[{vector}]");
    e.query("p", &nested, &cfg).unwrap();
    assert!(
        e.query(
            "p",
            &format!("INSERT INTO nested VALUES (ARRAY<VECTOR>[{wrong}])"),
            &cfg
        )
        .is_err()
    );
    e.query(
        "p",
        &format!(
            "CREATE TABLE nested_struct (s STRUCT<a VECTOR(2)>) AS SELECT STRUCT({vector} AS a)"
        ),
        &cfg,
    )
    .unwrap();
    assert!(
        e.query(
            "p",
            &format!("UPDATE nested_struct SET s=STRUCT({wrong} AS a)"),
            &cfg
        )
        .is_err()
    );
    assert!(
        e.query("p", "CREATE TABLE invalid (v VECTOR(0))", &cfg)
            .is_err()
    );
    assert!(
        e.query("p", "CREATE TABLE invalid (v VECTOR(4294967296))", &cfg)
            .is_err()
    );
    assert!(
        e.query(
            "p",
            "CREATE TABLE invalid (v ARRAY<VECTOR(2)) AS SELECT 1 > 0",
            &cfg
        )
        .is_err()
    );
    e.query("p", &format!("CREATE TABLE quoted (`values` ARRAY<VECTOR(2)>, `other` INT64) AS SELECT ARRAY<VECTOR>[{vector}], 7"), &cfg).unwrap();
    assert_eq!(
        e.query("p", "SELECT other FROM quoted", &cfg).unwrap().rows[0],
        json!({"other":7})
    );
    let sql = format!(
        "SELECT SAFE_CAST(ARRAY<VECTOR>[{vector}] AS ARRAY<VECTOR(3)>) IS NULL AS a, (SAFE_CAST(STRUCT({vector} AS v, 7 AS n) AS STRUCT<v VECTOR(3), n INT64>)).v IS NULL AS b, (SAFE_CAST(STRUCT({vector} AS v, 7 AS n) AS STRUCT<v VECTOR(3), n INT64>)).n AS n"
    );
    let result = e.query("p", &sql, &cfg).unwrap();
    assert_eq!(result.rows[0], json!({"a":true,"b":true,"n":7}));
    let result = e.query("p", &format!("SELECT VECTOR_DIMENSION_COUNT((SAFE_CAST(STRUCT({vector} AS v) AS STRUCT<v VECTOR(2)>)).v) AS n, SAFE_CAST(CAST(NULL AS ARRAY<VECTOR>) AS ARRAY<VECTOR(2)>) IS NULL AS a"), &cfg).unwrap();
    assert_eq!(result.rows[0], json!({"n":2,"a":true}));
}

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
