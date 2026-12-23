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

#[cfg(feature = "collation")]
#[test]
fn search_collated_arrays_preserves_values() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ARRAY_OFFSET(ARRAY<STRING>[COLLATE('A','und:ci'), 'a', 'b'], 'a') AS first, ARRAY_OFFSETS([COLLATE('A','und:ci'), 'a', 'b'], x -> x = 'a') AS offsets", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"first":0,"offsets":[0,1]})]);
    assert!(
        e.query(
            "p",
            "SELECT ARRAY_FIND([COLLATE('a','und:ci')], COLLATE('a','binary'))",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT ARRAY_FIND([COLLATE('A','und:ci')], 'a') = 'a'",
            &json!({})
        )
        .is_err()
    );
}

#[cfg(feature = "collation")]
#[test]
fn zipped_collated_fields_keep_scoped_comparison() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT a = 'a' AS a_ok, b = 'B' AS b_ok FROM UNNEST(ARRAY_ZIP(['a','a'] AS a, [COLLATE('b','und:ci'), COLLATE('b','und:ci')] AS b)) WITH OFFSET ORDER BY OFFSET", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a_ok":true,"b_ok":true}),
            json!({"a_ok":true,"b_ok":true})
        ]
    );
    assert!(
        e.query(
            "p",
            "SELECT b FROM UNNEST(ARRAY_ZIP([1] AS a, [COLLATE('B','und:ci')] AS b))",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT *, b = 'b' FROM UNNEST(ARRAY_ZIP([1] AS a, [COLLATE('B','und:ci')] AS b))",
            &json!({})
        )
        .is_err()
    );
    assert!(e.query("p", "SELECT b = 'b' FROM UNNEST(ARRAY_ZIP([1] AS a, [COLLATE('B','und:ci')] AS b)) ORDER BY b", &json!({})).is_err());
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

#[test]
fn array_zip_positional_transformation() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_ZIP([1,2], ['a','b'], (x,y) -> x, mode => 'STRICT') AS z";
    let result = engine.query("p", sql, &serde_json::json!({})).unwrap();
    assert_eq!(result.rows[0]["z"], serde_json::json!([1, 2]));
    let sql =
        "SELECT ARRAY_ZIP([1,2], ['a','b'], (x,y) -> STRUCT(x AS first,y), mode => 'STRICT') AS z";
    let result = engine.query("p", sql, &serde_json::json!({})).unwrap();
    assert_eq!(result.rows[0]["z"][0]["first"], 1);
    assert_eq!(result.rows[0]["z"][0]["y"], "a");
    let sql = "SELECT ARRAY_ZIP(['->'], [1], (x,y) -> x) AS z";
    let result = engine.query("p", sql, &serde_json::json!({})).unwrap();
    assert_eq!(result.rows[0]["z"], serde_json::json!(["->"]));
}

#[test]
fn generate_date_array_accepts_string_literals() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let r = engine
        .query(
            "p",
            "SELECT GENERATE_DATE_ARRAY('2024-02-28', '2024-03-01') AS dates",
            &serde_json::json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows[0]["dates"],
        serde_json::json!(["2024-02-28", "2024-02-29", "2024-03-01"])
    );
}

#[test]
fn array_constructor_with_struct_elements() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_CONCAT(ARRAY[STRUCT(1 AS i)], ARRAY[STRUCT(2 AS i)]) AS z";
    let r = engine
        .query("p", sql, &serde_json::json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows[0]["z"], serde_json::json!([{"i":1},{"i":2}]));
}

#[test]
fn array_search_value_overloads() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_FIND(a,'a') AS found, ARRAY_OFFSET(a,'a') AS off, ARRAY_OFFSETS(a,'a') AS offsets, ARRAY_FIND(a,CAST(NULL AS STRING)) AS missing FROM (SELECT ['a','b','a',NULL] a)";
    let result = engine
        .query("p", sql, &serde_json::json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        result.rows[0],
        serde_json::json!({"found":"a","off":0,"offsets":[0,2],"missing":null})
    );
    let sql = "SELECT ARRAY_OFFSET(['a','b','a'], 'a', 'LAST') AS n, ARRAY_FIND_ALL(['a'], CAST(NULL AS STRING)) IS NULL AS null_array, ARRAY_OFFSET([CAST('NaN' AS FLOAT64)], CAST('NaN' AS FLOAT64)) AS nan";
    let result = engine.query("p", sql, &serde_json::json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        serde_json::json!({"n":2,"null_array":true,"nan":null})
    );
}

#[test]
#[cfg(feature = "collation")]
fn array_search_value_collation() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_FIND(['É','x'], COLLATE('é','und:ci')) AS v, ARRAY_OFFSET(['a','b'], COLLATE('A','und:ci')) AS n";
    let result = engine.query("p", sql, &serde_json::json!({})).unwrap();
    assert_eq!(result.rows[0], serde_json::json!({"v":"É","n":0}));
}

#[test]
fn array_is_distinct_counts_nulls_and_grouped_nan() {
    let e = bq_engine::Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_IS_DISTINCT(NULL) AS n, ARRAY_IS_DISTINCT([NULL]) AS one, ARRAY_IS_DISTINCT([NULL,NULL]) AS two, ARRAY_IS_DISTINCT([STRUCT(1),STRUCT(1)]) AS structs, ARRAY_IS_DISTINCT([CAST('NaN' AS FLOAT64),CAST('NaN' AS FLOAT64)]) AS nan";
    let r = e
        .query("p", sql, &serde_json::json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        r.rows[0],
        serde_json::json!({"n":null,"one":true,"two":false,"structs":false,"nan":false})
    );
}

#[test]
fn safe_array_first_and_last_empty_subquery() {
    let e = bq_engine::Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT x FROM UNNEST([1,2,3]) x) SELECT SAFE.ARRAY_FIRST(ARRAY(SELECT x FROM t WHERE FALSE)) AS a, SAFE.ARRAY_LAST(ARRAY(SELECT x FROM t WHERE FALSE)) AS b";
    let r = e
        .query("p", sql, &serde_json::json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows[0], serde_json::json!({"a":null,"b":null}));
}

#[test]
fn array_first_n_boundaries() {
    let e = bq_engine::Engine::open(None).unwrap();
    let sql = "SELECT ARRAY_FIRST_N([1,2,3],2) AS a, ARRAY_FIRST_N([1],3) AS b, ARRAY_FIRST_N([1],0) AS c, ARRAY_FIRST_N(NULL,2) IS NULL AS d";
    let r = e.query("p", sql, &serde_json::json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        serde_json::json!({"a":[1,2],"b":[1],"c":[],"d":true})
    );
    assert!(
        e.query("p", "SELECT ARRAY_FIRST_N([1], -1)", &serde_json::json!({}))
            .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT ARRAY_FIRST_N([1], 1.5)",
            &serde_json::json!({})
        )
        .is_err()
    );
}

#[test]
fn bignumeric_lambda_between_preserves_precision() {
    let e = bq_engine::Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ARRAY_OFFSETS(ARRAY<BIGNUMERIC>[0,1,1.00000000000000000000000000000000000001,NULL], e -> e BETWEEN 0 AND 1) AS x, ARRAY_OFFSETS([CAST('NaN' AS FLOAT64),1.0,NULL], e -> e BETWEEN 0 AND 1) AS y", &serde_json::json!({})).unwrap();
    assert_eq!(r.rows, vec![serde_json::json!({"x":[0,1],"y":[1]})]);
}
