use bq_engine::Engine;
use serde_json::json;

#[test]
fn json_set_creates_and_pads_paths_in_order() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("JSON_SET(JSON '[1]', '$[3]', 42)", "[1,null,null,42]"),
        (
            "JSON_SET(JSON '{}', '$.x[2].y', 42)",
            "{\"x\":[null,null,{\"y\":42}]}",
        ),
        (
            "JSON_SET(JSON '{}', '$.x', JSON '[]', '$.x[2]', 42)",
            "{\"x\":[null,null,42]}",
        ),
        (
            "JSON_SET(JSON '{}', '$.a', 1, '$.b', 2)",
            "{\"a\":1,\"b\":2}",
        ),
        ("JSON_SET(JSON '{\"a\":1}', '$.a.x', 2)", "{\"a\":1}"),
        ("JSON_SET(JSON '[1]', '$[1]', 2)", "[1,2]"),
        (
            "JSON_SET(JSON '{}', '$.x', 2, create_if_missing => FALSE)",
            "{}",
        ),
        ("JSON_SET(JSON 'null', '$.x', 1)", "{\"x\":1}"),
        ("JSON_SET(JSON '{\"x\":1}', NULL, 2)", "{\"x\":1}"),
        (
            "JSON_SET(JSON '{\"x\":1}', '$.x', 2, create_if_missing => NULL)",
            "{\"x\":1}",
        ),
        (
            "JSON_SET(JSON '{\"x\":1}', '$.x', JSON 'null')",
            "{\"x\":null}",
        ),
    ] {
        let out = e
            .query(
                "p",
                &format!("SELECT {sql} AS v, TYPEOF({sql}) AS t"),
                &json!({}),
            )
            .unwrap();
        assert_eq!(out.rows[0]["v"], expected, "{sql}");
        assert_eq!(out.rows[0]["t"], "JSON");
        assert_eq!(out.schema["fields"][0]["type"], "JSON");
    }
    assert!(
        e.query(
            "p",
            "SELECT JSON_SET(JSON '[]', '$[1000001]', 1)",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn percentile_null_treatment_and_boundaries() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT DISTINCT PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER() AS c, PERCENTILE_DISC(x, 0.5 RESPECT NULLS) OVER() AS d, PERCENTILE_CONT(x, 0.5 IGNORE NULLS) OVER() AS ci, PERCENTILE_DISC(x, 0.5 IGNORE NULLS) OVER() AS di FROM UNNEST([NULL,2,4,6]) x";
    let out = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(out.rows[0], json!({"c":3.0,"d":2,"ci":4.0,"di":4}));
    assert_eq!(out.schema["fields"][0]["type"], "FLOAT");
    assert_eq!(out.schema["fields"][1]["type"], "INTEGER");
    let out = e.query("p", "SELECT DISTINCT PERCENTILE_CONT(x, 0 RESPECT NULLS) OVER() AS lo, PERCENTILE_DISC(x, 1 RESPECT NULLS) OVER() AS hi FROM UNNEST([NULL,2,4,6]) x", &json!({})).unwrap();
    assert!(out.rows[0]["lo"].is_null());
    assert_eq!(out.rows[0]["hi"], 6);
    let out = e.query("p", "SELECT DISTINCT PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER() AS c, PERCENTILE_DISC(x, 0.5 RESPECT NULLS) OVER() AS d FROM UNNEST([NULL,NULL]) x", &json!({})).unwrap();
    assert!(out.rows[0]["c"].is_null() && out.rows[0]["d"].is_null());
    let out = e.query("p", "SELECT DISTINCT PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER() AS c, PERCENTILE_DISC(x, 0.5 RESPECT NULLS) OVER() AS d, PERCENTILE_CONT(x, 0.5) OVER() AS default_c, PERCENTILE_DISC(x, 0.5) OVER() AS default_d FROM UNNEST([NULL,2]) x", &json!({})).unwrap();
    assert_eq!(
        out.rows[0],
        json!({"c":2.0,"d":null,"default_c":2.0,"default_d":2})
    );
    let out = e.query("p", "WITH t AS (SELECT 1 g, NULL x UNION ALL SELECT 1, 2 UNION ALL SELECT 2, 4 UNION ALL SELECT 2, 6) SELECT DISTINCT g, PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER(PARTITION BY g) AS c FROM t ORDER BY g", &json!({})).unwrap();
    assert_eq!(
        out.rows,
        vec![json!({"g":1,"c":2.0}), json!({"g":2,"c":5.0})]
    );
    let out = e.query("p", "SELECT DISTINCT TYPEOF(PERCENTILE_CONT(x, NUMERIC '0.5' RESPECT NULLS) OVER()) AS t FROM UNNEST([NUMERIC '1', NUMERIC '3']) x", &json!({})).unwrap();
    assert_eq!(out.rows[0]["t"], "NUMERIC");
}

#[test]
fn percentile_respect_nulls_orders_nan_before_infinity() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH p AS (SELECT DISTINCT PERCENTILE_CONT(x, 0 RESPECT NULLS) OVER() AS n, PERCENTILE_CONT(x, 0.25 RESPECT NULLS) OVER() AS nan, PERCENTILE_CONT(x, 0.5 RESPECT NULLS) OVER() AS mid, PERCENTILE_CONT(x, 1 RESPECT NULLS) OVER() AS hi, PERCENTILE_DISC(x, 0.4 RESPECT NULLS) OVER() AS d FROM UNNEST([CAST(NULL AS FLOAT64), CAST('NaN' AS FLOAT64), CAST('-inf' AS FLOAT64), 1.0, CAST('inf' AS FLOAT64)]) x) SELECT n IS NULL AS n, IS_NAN(nan) AS nan, IS_INF(mid) AND SIGN(mid) = -1 AS mid, IS_INF(hi) AND SIGN(hi) = 1 AS hi, IS_NAN(d) AS d FROM p";
    let row = e.query("p", sql, &json!({})).unwrap().rows.remove(0);
    assert_eq!(
        row,
        json!({"n":true,"nan":true,"mid":true,"hi":true,"d":true})
    );
}

#[test]
fn json_remove_and_strip_nulls_respect_paths_and_options() {
    let e = Engine::open(None).unwrap();
    for (expr, expected) in [
        ("JSON_REMOVE(JSON '[1,2,3,4]', '$[1]', '$[1]')", "[1,4]"),
        (
            "JSON_REMOVE(JSON '{\"a\":1,\"b\":2}', '$.missing', '$.a')",
            "{\"b\":2}",
        ),
        ("JSON_REMOVE(JSON '{\"a\":1}', NULL)", "{\"a\":1}"),
        (
            "JSON_STRIP_NULLS(JSON '{\"a\":null,\"b\":[1,null,2]}')",
            "{\"b\":[1,2]}",
        ),
        (
            "JSON_STRIP_NULLS(JSON '{\"a\":null,\"b\":[1,null,2]}', '$.b')",
            "{\"a\":null,\"b\":[1,2]}",
        ),
        (
            "JSON_STRIP_NULLS(JSON '{\"a\":null,\"b\":[null]}', include_arrays => FALSE, remove_empty => TRUE)",
            "{\"b\":[null]}",
        ),
        (
            "JSON_STRIP_NULLS(JSON '{\"a\":[null]}', remove_empty => TRUE)",
            "null",
        ),
        (
            "JSON_STRIP_NULLS(JSON '{\"a\":null}', include_arrays => NULL)",
            "{\"a\":null}",
        ),
    ] {
        let out = e
            .query(
                "p",
                &format!("SELECT {expr} AS v, TYPEOF({expr}) AS t"),
                &json!({}),
            )
            .unwrap();
        assert_eq!(out.rows[0]["v"], expected, "{expr}");
        assert_eq!(out.rows[0]["t"], "JSON");
    }
    assert!(
        e.query("p", "SELECT JSON_REMOVE(JSON '{}', '$')", &json!({}))
            .is_err()
    );
}

#[test]
fn parse_json_modes_and_lax_float_and_json_null() {
    let e = Engine::open(None).unwrap();
    e.query(
        "p",
        "SELECT PARSE_JSON('18446744073709551616', wide_number_mode => 'exact')",
        &json!({}),
    )
    .unwrap();
    assert!(
        e.query(
            "p",
            "SELECT PARSE_JSON('18446744073709551617', wide_number_mode => 'exact')",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT PARSE_JSON('{\"x\":[0.10000000000000001]}')",
            &json!({})
        )
        .is_err()
    );
    let out = e.query("p", "SELECT PARSE_JSON('{\"v\":18446744073709551615}') AS v, JSON_TYPE(TO_JSON(CAST(NULL AS INT64))) AS t, TO_JSON(CAST(NULL AS INT64)) IS NULL AS is_null, LAX_FLOAT64(JSON 'true') AS b, LAX_FLOAT64(JSON '\"2.5\"') AS n, LAX_FLOAT64(JSON '{}') AS o", &json!({})).unwrap();
    assert_eq!(out.rows[0]["t"], "null");
    assert_eq!(out.rows[0]["is_null"], false);
    assert!(out.rows[0]["b"].is_null() && out.rows[0]["o"].is_null());
    assert_eq!(out.rows[0]["n"], 2.5);
    let out = e.query("p", "SELECT IS_NAN(LAX_FLOAT64(JSON '\"NaN\"')) AS nan, IS_INF(LAX_FLOAT64(JSON '\"-InFiNiTy\"')) AS inf, LAX_FLOAT64(JSON '\"1e100\"') AS wide, LAX_FLOAT64(JSON '\"+1.5\"') AS plus", &json!({})).unwrap();
    assert_eq!(
        out.rows[0],
        json!({"nan":true,"inf":true,"wide":null,"plus":1.5})
    );
    assert!(
        e.query(
            "p",
            "SELECT PARSE_JSON('{\"v\":922337203685477580701}')",
            &json!({})
        )
        .is_err()
    );
    let out = e
        .query(
            "p",
            "SELECT PARSE_JSON('{\"v\":922337203685477580701}', wide_number_mode => 'round') AS v",
            &json!({}),
        )
        .unwrap();
    let parsed: serde_json::Value =
        serde_json::from_str(out.rows[0]["v"].as_str().unwrap()).unwrap();
    assert_eq!(parsed["v"].as_f64().unwrap(), 922337203685477580701_f64);
    assert!(
        e.query(
            "p",
            "SELECT PARSE_JSON('1', wide_number_mode => 'invalid')",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn to_json_string_encodes_wide_ints_nonfinite_and_bytes_recursively() {
    let e = Engine::open(None).unwrap();
    for (expr, expected) in [
        ("TO_JSON_STRING(9007199254740992)", "9007199254740992"),
        ("TO_JSON_STRING(9007199254740993)", "\"9007199254740993\""),
        ("TO_JSON_STRING(-9007199254740993)", "\"-9007199254740993\""),
        ("TO_JSON_STRING(CAST('NaN' AS FLOAT64))", "\"NaN\""),
        (
            "TO_JSON_STRING(CAST('Infinity' AS FLOAT64))",
            "\"Infinity\"",
        ),
        (
            "TO_JSON_STRING(CAST('-Infinity' AS FLOAT64))",
            "\"-Infinity\"",
        ),
        ("TO_JSON_STRING(b'hello')", "\"aGVsbG8=\""),
        (
            "TO_JSON_STRING(STRUCT(9007199254740993 AS n, b'hello' AS b, [b'hello'] AS a))",
            "{\"n\":\"9007199254740993\",\"b\":\"aGVsbG8=\",\"a\":[\"aGVsbG8=\"]}",
        ),
    ] {
        let out = e
            .query(
                "p",
                &format!("SELECT {expr} AS v, TYPEOF({expr}) AS t"),
                &json!({}),
            )
            .unwrap();
        assert_eq!(out.rows[0]["v"], expected, "{expr}");
        assert_eq!(out.rows[0]["t"], "STRING");
    }
}

#[test]
fn json_keys_modes_depth_and_escaping() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT JSON_KEYS(JSON '{\"a\":[[{\"b\":1}]],\"x.y\":{\"z\":0}}') AS strict, JSON_KEYS(JSON '{\"a\":[[{\"b\":1}]],\"x.y\":{\"z\":0}}', mode => 'lax') AS lax, JSON_KEYS(JSON '{\"a\":[[{\"b\":1}]],\"x.y\":{\"z\":0}}', mode => 'lax recursive') AS recursive, JSON_KEYS(JSON '{\"a\":{\"b\":1}}', 1) AS shallow", &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"strict":["\"x.y\"","\"x.y\".z","a"],"lax":["\"x.y\"","\"x.y\".z","a"],"recursive":["\"x.y\"","\"x.y\".z","a","a.b"],"shallow":["a"]})
    );
    assert!(
        e.query("p", "SELECT JSON_KEYS(JSON '{}', 0)", &json!({}))
            .is_err()
    );
    let result = e.query("p", "SELECT JSON_KEYS(JSON '{\"a\":{\"b\":1}}', NULL) AS depth_null, JSON_KEYS(JSON '{}', mode => NULL) AS mode_null, JSON_KEYS(CAST(NULL AS JSON)) AS input_null, JSON_KEYS(JSON '{\"a\":[{\"b\":2},{\"b\":3}]}', mode => 'lax') AS dedup", &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"depth_null":["a","a.b"],"mode_null":null,"input_null":null,"dedup":["a","a.b"]})
    );
    assert_eq!(result.schema["fields"][0]["type"], "STRING");
    assert_eq!(result.schema["fields"][0]["mode"], "REPEATED");
    assert!(
        e.query(
            "p",
            "SELECT JSON_KEYS(JSON '{}', mode => 'bad')",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn contains_substr_scans_values_with_unicode_and_nulls() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CONTAINS_SUBSTR('Ⅸ day', 'ix') AS unicode, CONTAINS_SUBSTR(('abc', ['def', NULL], 'xyz'), 'xyz') AS found, CONTAINS_SUBSTR(('abc', NULL), 'xyz') AS unknown, CONTAINS_SUBSTR(('abc', 'def'), 'xyz') AS absent, CONTAINS_SUBSTR(JSON '{\"lunch\":\"soup\"}', 'lunch') AS values_only, CONTAINS_SUBSTR(JSON '{\"lunch\":\"soup\"}', 'lunch', json_scope => 'JSON_KEYS') AS keys";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows[0],
        json!({"unicode":true,"found":true,"unknown":null,"absent":false,"values_only":false,"keys":true})
    );
    assert!(
        e.query("p", "SELECT CONTAINS_SUBSTR('x', NULL)", &json!({}))
            .is_err()
    );
}

#[test]
fn json_string_table_aliases_do_not_capture_lambda() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT TO_JSON_STRING(t) AS j FROM (SELECT 1 AS __bq_json_arg, 2 AS x) t";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"j":"{\"__bq_json_arg\":1,\"x\":2}"})]
    );
    let nested = "SELECT TO_JSON_STRING(TO_JSON_STRING(t)) AS j FROM (SELECT 1 AS __bq_json_arg) t";
    assert!(e.query("p", nested, &json!({})).is_ok());
}
