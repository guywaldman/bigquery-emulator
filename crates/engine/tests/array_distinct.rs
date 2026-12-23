use serde_json::json;
#[test]
fn array_distinct_preserves_first_values_and_nulls() {
    let e = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT ARRAY_DISTINCT([2,1,3,1]) AS a",
            json!({"a":[2,1,3]}),
        ),
        (
            "SELECT ARRAY_DISTINCT([1,NULL,1,NULL]) AS a",
            json!({"a":[1,null]}),
        ),
        (
            "SELECT ARRAY_DISTINCT(CAST(NULL AS ARRAY<INT64>)) AS a",
            json!({"a":null}),
        ),
        (
            "SELECT ARRAY_DISTINCT(ARRAY<INT64>[]) AS a",
            json!({"a":[]}),
        ),
        (
            "SELECT ARRAY_DISTINCT(['a','b','a']) AS a",
            json!({"a":["a","b"]}),
        ),
        (
            "SELECT ARRAY_DISTINCT([STRUCT(1 AS x),STRUCT(1 AS x),STRUCT(2 AS x)]) AS a",
            json!({"a":[{"x":1},{"x":2}]}),
        ),
    ] {
        assert_eq!(
            e.query("p", sql, &json!({}))
                .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
                .rows,
            vec![expected],
            "{sql}"
        );
    }
    let sql = "SELECT id,ARRAY_DISTINCT(a) AS v FROM (SELECT 1 id,[2,1,2] a UNION ALL SELECT 2,[3,3]) ORDER BY id";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"id":1,"v":[2,1]}), json!({"id":2,"v":[3]})]
    );
    let q = "SELECT ARRAY_LENGTH(ARRAY_DISTINCT([CAST('NaN' AS FLOAT64),1.0,CAST('NaN' AS FLOAT64)])) AS n";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"n":2})]
    );
}

#[cfg(feature = "collation")]
#[test]
fn array_distinct_respects_case_insensitive_collation() {
    let e = bq_engine::Engine::open(None).unwrap();
    let q = "SELECT ARRAY_DISTINCT([COLLATE('a','und:ci'),COLLATE('B','und:ci'),COLLATE('A','und:ci'),COLLATE('b','und:ci')]) AS a";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":["a","B"]})]
    );
}
