use serde_json::json;
#[test]
fn json_array_converts_bignumeric_values_without_exposing_physical_struct() {
    let e = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT JSON_ARRAY(BIGNUMERIC '1') AS v", "[1]"),
        ("SELECT TO_JSON(BIGNUMERIC '1') AS v", "1"),
        (
            "SELECT JSON_ARRAY(STRUCT(BIGNUMERIC '2' AS n)) AS v",
            "[{\"n\":2}]",
        ),
    ] {
        assert_eq!(
            e.query("p", sql, &json!({})).unwrap().rows,
            vec![json!({"v":expected})],
            "{sql}"
        );
    }
    let q = "SELECT TO_JSON(STRUCT(BIGNUMERIC '2' AS n,b'hello' AS b,CAST('NaN' AS FLOAT64) AS f)) AS v";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(result.rows[0]["v"].as_str().unwrap()).unwrap(),
        json!({"n":2,"b":"aGVsbG8=","f":"NaN"})
    );
    assert!(
        e.query(
            "p",
            "SELECT JSON_ARRAY(BIGNUMERIC '1.111111111111111111')",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn json_object_keeps_first_key_and_converts_values() {
    let e = bq_engine::Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT JSON_OBJECT('a',1,'a',2,'b',BIGNUMERIC '3') AS v",
            r#"{"a":1,"b":3}"#,
        ),
        (
            "SELECT JSON_OBJECT(['a','b'],[1,2]) AS v",
            r#"{"a":1,"b":2}"#,
        ),
        ("SELECT JSON_OBJECT() AS v", "{}"),
        ("SELECT JSON_OBJECT('a',NULL) AS v", r#"{"a":null}"#),
    ] {
        assert_eq!(
            e.query("p", sql, &json!({})).unwrap().rows,
            vec![json!({"v":expected})],
            "{sql}"
        );
    }
    assert_eq!(
        e.query(
            "p",
            "SELECT SAFE.JSON_OBJECT(CAST(NULL AS ARRAY<STRING>),[1]) AS v",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"v":null})]
    );
    let q = "SELECT id, JSON_OBJECT(ARRAY_AGG(k), ARRAY_AGG(v)) AS obj FROM UNNEST([STRUCT(1 AS id, 'a' AS k, 10 AS v),STRUCT(1 AS id,'b' AS k,20 AS v),STRUCT(2 AS id,'c' AS k,30 AS v)]) GROUP BY id ORDER BY id";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"obj":"{\"a\":10,\"b\":20}"}),
            json!({"id":2,"obj":"{\"c\":30}"})
        ]
    );
    for sql in [
        "SELECT SAFE.JSON_OBJECT('a',BIGNUMERIC '1.111111111111111111') AS v",
        "SELECT SAFE.JSON_OBJECT(b'a',1) AS v",
    ] {
        assert_eq!(
            e.query("p", sql, &json!({})).unwrap().rows,
            vec![json!({"v":null})],
            "{sql}"
        );
    }
    for sql in [
        "SELECT JSON_OBJECT(b'a',1)",
        "SELECT JSON_OBJECT(['a'],[1,2])",
        "SELECT JSON_OBJECT(NULL,1)",
        "SELECT JSON_OBJECT('a',BIGNUMERIC '1.111111111111111111')",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}
