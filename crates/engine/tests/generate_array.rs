use bq_engine::Engine;
use serde_json::json;

#[test]
fn generated_numeric_arrays_are_typed_and_bounded() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT GENERATE_ARRAY(1,5) AS a, GENERATE_ARRAY(5,1,-2) AS b, GENERATE_ARRAY(1.59,3.14) AS c, GENERATE_ARRAY(1,5,-1) AS empty, GENERATE_ARRAY(5,NULL) IS NULL AS n";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":[1,2,3,4,5],"b":[5,3,1],"c":[1.59,2.59],"empty":[],"n":true})]
    );
    for sql in [
        "SELECT GENERATE_ARRAY(1,2,0)",
        "SELECT GENERATE_ARRAY(1,1048577)",
        "SELECT GENERATE_ARRAY(CAST('NaN' AS FLOAT64),1.0)",
        "SELECT GENERATE_ARRAY(1.0,5.0,CAST('Infinity' AS FLOAT64))",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let result = e.query("p", "SELECT GENERATE_ARRAY(NUMERIC '0.1', NUMERIC '0.3', NUMERIC '0.1') AS n, GENERATE_ARRAY(BIGNUMERIC '0.1', BIGNUMERIC '0.3', BIGNUMERIC '0.1') AS b", &json!({})).unwrap();
    assert_eq!(
        result.rows[0]["n"],
        json!(["0.100000000", "0.200000000", "0.300000000"])
    );
    assert_eq!(result.rows[0]["b"][0]["__bq_bignumeric"], "0.1");
    assert_eq!(result.rows[0]["b"][2]["__bq_bignumeric"], "0.3");
}

#[test]
fn generated_integer_unnest_keeps_type() {
    let e = Engine::open(None).unwrap();
    assert_eq!(
        e.query(
            "p",
            "SELECT x FROM UNNEST(GENERATE_ARRAY(0,2)) x",
            &json!({})
        )
        .unwrap()
        .rows
        .len(),
        3
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT TYPEOF(x) AS t FROM UNNEST(GENERATE_ARRAY(0,2)) x LIMIT 1",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"t":"INT64"})]
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT MOD(x,2) AS n FROM UNNEST(GENERATE_ARRAY(0,2)) x ORDER BY x",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"n":0}), json!({"n":1}), json!({"n":0})]
    );
}

#[test]
fn safe_generation_returns_null() {
    let e = Engine::open(None).unwrap();
    assert_eq!(
        e.query(
            "p",
            "SELECT SAFE.GENERATE_ARRAY(1, 2, 0) IS NULL AS n",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"n":true})]
    );
}

#[test]
fn mixed_numeric_arguments_choose_common_type() {
    let e = Engine::open(None).unwrap();
    let kinds = [
        ("1", "INTEGER"),
        ("NUMERIC '1'", "NUMERIC"),
        ("1.0", "FLOAT"),
        ("BIGNUMERIC '1'", "BIGNUMERIC"),
    ];
    for (a, _) in kinds {
        for (b, _) in kinds {
            for (step, _) in kinds {
                let sql = format!("SELECT GENERATE_ARRAY({a},{b},{step}) AS v");
                let r = e
                    .query("p", &sql, &json!({}))
                    .unwrap_or_else(|err| panic!("{sql}: {err}"));
                let expected = if [a, b, step].contains(&"1.0") {
                    "FLOAT"
                } else if [a, b, step].contains(&"BIGNUMERIC '1'") {
                    "BIGNUMERIC"
                } else if [a, b, step].contains(&"NUMERIC '1'") {
                    "NUMERIC"
                } else {
                    "INTEGER"
                };
                assert_eq!(r.schema["fields"][0]["type"], expected, "{sql}");
                assert_eq!(r.schema["fields"][0]["mode"], "REPEATED", "{sql}");
                let expected_value = match expected {
                    "INTEGER" => json!(1),
                    "FLOAT" => json!(1.0),
                    "NUMERIC" => json!("1.000000000"),
                    _ => json!({"__bq_bignumeric":"1"}),
                };
                assert_eq!(r.rows[0]["v"], json!([expected_value]), "{sql}");
            }
        }
    }
}

#[test]
fn integer_boundaries_and_float_nonfinite_inputs() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT GENERATE_ARRAY(CAST('9223372036854775807' AS INT64), CAST('9223372036854775807' AS INT64), 1) AS hi, GENERATE_ARRAY(CAST('-9223372036854775808' AS INT64), CAST('-9223372036854775808' AS INT64), -1) AS lo, ARRAY_LENGTH(GENERATE_ARRAY(CAST('Infinity' AS FLOAT64), CAST('Infinity' AS FLOAT64))) AS inf";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"hi":[9223372036854775807i64],"lo":[-9223372036854775808i64],"inf":1})]
    );
    assert!(
        e.query(
            "p",
            "SELECT ARRAY_LENGTH(GENERATE_ARRAY(1, 1048576 - x)) FROM UNNEST([0,1,2]) x",
            &json!({})
        )
        .is_err()
    );
    let sql = "SELECT x FROM UNNEST(GENERATE_ARRAY(1,4)) x WHERE x > 1 AND x < 4 ORDER BY x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"x":2}), json!({"x":3})]
    );
}

#[test]
fn null_argument_preserves_common_array_type() {
    let e = Engine::open(None).unwrap();
    for (value, expected) in [
        ("1", "INTEGER"),
        ("NUMERIC '1'", "NUMERIC"),
        ("1.0", "FLOAT"),
        ("BIGNUMERIC '1'", "BIGNUMERIC"),
    ] {
        let sql = format!("SELECT GENERATE_ARRAY(NULL,{value}) AS v");
        let result = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|error| panic!("{sql}: {error}"));
        assert_eq!(result.schema["fields"][0]["type"], expected, "{sql}");
        assert!(result.rows[0]["v"].is_null(), "{sql}");
    }
}

#[test]
fn decimal_arrays_can_be_unnested() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT COUNT(*) AS n FROM UNNEST(GENERATE_ARRAY(NUMERIC '0.1', NUMERIC '0.3', NUMERIC '0.1')) x",
        "SELECT COUNT(*) AS n FROM UNNEST(GENERATE_ARRAY(BIGNUMERIC '0.1', BIGNUMERIC '0.3', BIGNUMERIC '0.1')) x",
    ] {
        assert_eq!(
            e.query("p", sql, &json!({}))
                .unwrap_or_else(|error| panic!("{sql}: {error}"))
                .rows,
            vec![json!({"n":3})]
        );
    }
    let sql = "SELECT COUNT(*) AS n FROM UNNEST(GENERATE_ARRAY(0.1, 0.3, 0.1)) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":2})]
    );
}
