use bq_engine::Engine;
use serde_json::json;

#[test]
fn find_and_offsets_use_google_sql_lambda() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_FIND(['a','b','b'], x -> x = 'b') AS first, ARRAY_FIND(['a','b','b'], x -> x = 'b', 'LAST') AS last, ARRAY_OFFSET(['a','b','b'], x -> x = 'b', 'LAST') AS off, ARRAY_OFFSETS(['a','b','b'], x -> x = 'b') AS offsets, ARRAY_FIND_ALL(['a','b','b'], x -> x = 'b') AS found";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"first":"b","last":"b","off":2,"offsets":[1,2],"found":["b","b"]})
    );
    let result = engine
        .query(
            "p",
            "SELECT ARRAY_FIND(CAST(NULL AS ARRAY<STRING>), x -> true) AS v",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["v"].is_null());
}

#[test]
fn typed_arrays_and_null_predicates() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT ARRAY_OFFSET(ARRAY<FLOAT>[1.1, 2.2, 3.3], e -> e < 3.0, 'FIRST') AS v",
            json!(0),
        ),
        (
            "SELECT ARRAY_OFFSET(ARRAY<INT32>[1, 2, 3], e -> e < 3, 'LAST') AS v",
            json!(1),
        ),
        (
            "SELECT ARRAY_OFFSET(ARRAY<UINT32>[1, 2, 3], e -> e < 3, 'FIRST') AS v",
            json!(0),
        ),
        (
            "SELECT ARRAY_OFFSET(ARRAY<BYTES>[b'f1', b'f2'], e -> e = b'f2') AS v",
            json!(1),
        ),
        (
            "SELECT ARRAY_OFFSET(ARRAY<TIME>[TIME '12:01:59', TIME '1:00:00'], e -> EXTRACT(HOUR FROM e) = 1, 'FIRST') AS v",
            json!(1),
        ),
        ("SELECT ARRAY_OFFSET([1, 2], e -> NULL) AS v", json!(null)),
    ] {
        let result = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        assert_eq!(result.rows[0]["v"], expected, "{sql}");
    }
}

#[test]
fn hash_comments_inside_union_are_preserved_as_comments() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT 1 AS v UNION ALL\n# comment with SELECT 9\nSELECT 2 AS v";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"v":1}), json!({"v":2})]);
}

#[test]
fn float32_widening_preserves_value() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT CAST(CAST(0.1 AS FLOAT) AS DOUBLE) AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["v"].as_f64().unwrap(), f64::from(0.1_f32));
}

#[test]
fn array_zip_modes_and_aliases() {
    let engine = Engine::open(None).unwrap();
    let result = engine
        .query(
            "p",
            "SELECT ARRAY_ZIP([1] AS a, ['x','y'] AS b, mode => 'PAD') AS z",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows[0]["z"],
        json!([{"a":1,"b":"x"},{"a":null,"b":"y"}])
    );
    let result = engine
        .query(
            "p",
            "SELECT ARRAY_ZIP([1,2] AS a, ['x'] AS b, mode => 'TRUNCATE') AS z",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["z"], json!([{"a":1,"b":"x"}]));
    let empty = engine
        .query("p", "SELECT ARRAY_ZIP([] AS a, []) AS z", &json!({}))
        .unwrap();
    assert_eq!(empty.schema["fields"][0]["fields"][0]["type"], "INTEGER");
    assert_eq!(empty.schema["fields"][0]["fields"][1]["type"], "INTEGER");
    let result = engine
        .query(
            "p",
            "SELECT SAFE.ARRAY_ZIP([1] AS a, ['x','y'] AS b) AS z",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["z"].is_null());
    assert!(
        engine
            .query(
                "p",
                "SELECT ARRAY_ZIP([1] AS a, ['x','y'] AS b)",
                &json!({})
            )
            .is_err()
    );
    let result = engine
        .query(
            "p",
            "SELECT ARRAY_ZIP(CAST(NULL AS ARRAY<INT64>) AS a, ['x'] AS b) AS z",
            &json!({}),
        )
        .unwrap();
    assert!(result.rows[0]["z"].is_null());
}

#[test]
fn array_zip_transformation() {
    let engine = Engine::open(None).unwrap();
    let sql =
        "SELECT ARRAY_ZIP([1,2], ['a','b'], transformation => (x,y) -> x > 1 OR y != 'a') AS z";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows[0]["z"], json!([false, true]));
    let sql = "SELECT ARRAY_ZIP([1], ['a','b'], mode => 'PAD', transformation => (x,y) -> STRUCT(x,y)) AS z";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0]["z"],
        json!([{"x":1,"y":"a"},{"x":null,"y":"b"}])
    );
}

#[test]
fn ctas_preserves_float32_before_widening() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE d.f AS SELECT CAST(0.1 AS FLOAT) AS value",
            &json!({}),
        )
        .unwrap();
    let result = engine
        .query(
            "p",
            "SELECT CAST(value AS DOUBLE) AS value FROM d.f",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows[0]["value"].as_f64().unwrap(),
        f64::from(0.1_f32)
    );
    let result = engine
        .query(
            "p",
            "SELECT value FROM d.f UNION ALL SELECT CAST(1 AS INT64) AS value",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows[0]["value"].as_f64().unwrap(),
        f64::from(0.1_f32)
    );
    let result = engine
        .query("p", "SELECT [CAST(0.1 AS FLOAT)] AS value", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows[0]["value"][0].as_f64().unwrap(),
        f64::from(0.1_f32)
    );
}
