use serde_json::json;

#[test]
fn null_distinct_and_membership_operators() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        ("NULL IS NOT DISTINCT FROM NULL", json!(true)),
        ("1 IS DISTINCT FROM NULL", json!(true)),
        ("2 IN UNNEST([1,2,3])", json!(true)),
        ("4 NOT IN UNNEST([1,2,3])", json!(true)),
        ("4 IN UNNEST([1,NULL,3])", json!(null)),
        ("4 NOT IN UNNEST([1,NULL,3])", json!(null)),
    ] {
        let sql = format!("SELECT {expr} AS v");
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            expected,
            "{expr}"
        );
    }
}

#[test]
fn arithmetic_overflow_and_bitwise_xor() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let query = |expr: &str| engine.query("p", &format!("SELECT {expr} AS v"), &json!({}));
    assert_eq!(query("5 ^ 3").unwrap().rows[0]["v"], 6);
    assert_eq!(query("1 | 2 & 4").unwrap().rows[0]["v"], 1);
    assert_eq!(query("5 ^ 3 & 2").unwrap().rows[0]["v"], 7);
    assert_eq!(query("5 & 3 ^ 2").unwrap().rows[0]["v"], 3);
    assert_eq!(query("'a|b'").unwrap().rows[0]["v"], "a|b");
    assert!(query("1 / 0").is_err());
    assert_eq!(query("SAFE_DIVIDE(1,0)").unwrap().rows[0]["v"], json!(null));
    assert!(query("9223372036854775807 + 1").is_err());
}

#[test]
fn shift_width_sign_and_errors() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        ("1 << 63", json!(i64::MIN)),
        ("1 << 64", json!(0)),
        ("-1 << 1", json!(-2)),
        ("-8 >> 1", json!(9223372036854775804_i64)),
        ("-8 >> 0", json!(-8)),
        ("1 >> 64", json!(0)),
        ("NULL >> 1", json!(null)),
    ] {
        let sql = format!("SELECT {expr} AS v");
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            expected,
            "{expr}"
        );
    }
    assert!(engine.query("p", "SELECT 1 << -1", &json!({})).is_err());
    assert!(engine.query("p", "SELECT 1 >> -1", &json!({})).is_err());
}

#[test]
fn array_subscript_bounds_and_null() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        ("[3,4,5][0]", json!(3)),
        ("[3,4,5][OFFSET(1)]", json!(4)),
        ("[3,4,5][ORDINAL(2)]", json!(4)),
        ("[3,4,5][SAFE_OFFSET(8)]", json!(null)),
        ("[3,4,5][SAFE_ORDINAL(-1)]", json!(null)),
        ("[3,4,5][OFFSET(NULL)]", json!(null)),
    ] {
        let sql = format!("SELECT {expr} AS v");
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            expected,
            "{expr}"
        );
    }
    for expr in ["[3,4,5][3]", "[3,4,5][OFFSET(-1)]", "[3,4,5][ORDINAL(0)]"] {
        assert!(
            engine
                .query("p", &format!("SELECT {expr}"), &json!({}))
                .is_err(),
            "{expr}"
        );
    }
}

#[test]
fn merge_conditions_and_view_columns() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let query = |sql: &str| {
        engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    };
    query("CREATE TABLE `p.d.t` (id INT64, n INT64)");
    query("INSERT INTO `p.d.t` VALUES (1, 1), (2, 2)");
    query("CREATE TABLE `p.d.s` (id INT64, n INT64)");
    query("INSERT INTO `p.d.s` VALUES (1, 4), (2, 8), (3, 9)");
    query(
        "MERGE INTO `p.d.t` t USING `p.d.s` s ON t.id=s.id WHEN MATCHED AND s.n=4 THEN UPDATE SET n=s.n WHEN MATCHED AND s.n=8 THEN DELETE WHEN NOT MATCHED THEN INSERT (id,n) VALUES (s.id,s.n)",
    );
    assert_eq!(
        query("SELECT * FROM `p.d.t` ORDER BY id").rows,
        vec![json!({"id":1,"n":4}), json!({"id":3,"n":9})]
    );
    query("CREATE VIEW IF NOT EXISTS `p.d.v` (renamed) AS SELECT id FROM `p.d.t`");
    assert_eq!(
        query("SELECT * FROM `p.d.v` ORDER BY renamed").rows,
        vec![json!({"renamed":1}), json!({"renamed":3})]
    );
}

#[test]
fn array_parameters_and_columns() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"name":"a","parameterType":{"type":"ARRAY","arrayType":{"type":"INT64"}},"parameterValue":{"arrayValues":[{"value":"1"},{"value":"2"}]}},{"name":"i","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    let result = engine
        .query("p", "SELECT @a[OFFSET(@i)] AS v", &config)
        .unwrap();
    assert_eq!(result.rows[0]["v"], 2);
    assert!(engine.query("p", "SELECT @a[OFFSET(4)]", &config).is_err());
    let result = engine
        .query(
            "p",
            "SELECT a[SAFE_OFFSET(4)] AS v FROM (SELECT [1,2] AS a)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["v"], json!(null));
}

#[test]
fn quantified_like_three_valued_logic() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        ("'apple' LIKE ANY ('a%','b%')", json!(true)),
        ("'apple' LIKE ALL ('a%','%e')", json!(true)),
        ("'apple' LIKE ANY ('z%',NULL)", json!(null)),
        ("'apple' LIKE ALL ('z%',NULL)", json!(false)),
        ("'apple' NOT LIKE ANY ('a%','z%')", json!(true)),
        ("'apple' NOT LIKE ALL ('a%','z%')", json!(false)),
        ("NULL LIKE ANY ('a%')", json!(null)),
        ("'apple' LIKE ANY UNNEST(['a%','z%'])", json!(true)),
        ("'apple' LIKE ANY UNNEST([])", json!(false)),
        ("NULL LIKE ALL UNNEST([])", json!(true)),
    ] {
        let sql = format!("SELECT {expr} AS v");
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            expected,
            "{expr}"
        );
    }
}

#[test]
fn bytes_bitwise_operators() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        (r"b'\x01' ^ b'\x02'", "Aw=="),
        (r"b'\x03' & b'\x01'", "AQ=="),
        (r"b'\x01' | b'\x02'", "Aw=="),
        (r"~b'\x00'", "/w=="),
        (r"b'\x80' >> 1", "QA=="),
        (r"b'\x80' << 1", "AA=="),
        (r"b'\x80' >> 99", "AA=="),
    ] {
        let sql = format!("SELECT {expr} AS v");
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            expected,
            "{expr}"
        );
    }
    assert!(
        engine
            .query("p", r"SELECT b'\x01' ^ b'\x01\x02'", &json!({}))
            .is_err()
    );
}

#[test]
fn json_literal_subscripts() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        (r#"JSON '[1,2,3]'[-1]"#, json!(null)),
        (r#"JSON '[1,2,3]'[0]"#, json!("1")),
        (r#"JSON '[1,2,3]'[5]"#, json!(null)),
        (r#"JSON '{"x":1}'['x']"#, json!("1")),
        (r#"JSON 'null'[0]"#, json!(null)),
    ] {
        let sql = format!("SELECT {expr} AS v");
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            expected,
            "{expr}"
        );
    }
}

#[test]
fn struct_literal_subscripts() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, value) in [
        ("STRUCT(1 AS a, 2 AS b)[OFFSET(0)]", 1),
        ("STRUCT(1 AS a, 2 AS b)[ORDINAL(2)]", 2),
        ("STRUCT(1 AS a, 2 AS b)[0]", 1),
    ] {
        assert_eq!(
            engine
                .query("p", &format!("SELECT {expr} AS v"), &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            value
        );
    }
    for expr in [
        "STRUCT(1 AS a)[OFFSET(1)]",
        "STRUCT(1 AS a)[SAFE_OFFSET(0)]",
    ] {
        assert!(
            engine
                .query("p", &format!("SELECT {expr}"), &json!({}))
                .is_err()
        );
    }
}

#[test]
fn timestamp_interval_arithmetic_is_utc() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        (
            "UNIX_SECONDS(TIMESTAMP '2024-01-01 00:00:00+00' + INTERVAL 1 DAY)",
            1704153600_i64,
        ),
        (
            "UNIX_SECONDS(TIMESTAMP '2024-01-01 00:00:00+00' - INTERVAL 1 HOUR)",
            1704063600_i64,
        ),
    ] {
        assert_eq!(
            engine
                .query("p", &format!("SELECT {expr} AS v"), &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            expected
        );
    }
    let result = engine
        .query(
            "p",
            "SELECT TIMESTAMP '2024-01-01 00:00:00+00' + INTERVAL 1 DAY AS v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "TIMESTAMP");
}

#[test]
fn baseline_operator_families() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (expr, expected) in [
        ("1+2*3", json!(7)),
        ("-(-3)", json!(3)),
        ("5/2", json!(2.5)),
        ("MOD(-5,2)", json!(-1)),
        ("TRUE AND NULL", json!(null)),
        ("FALSE OR NULL", json!(null)),
        ("NOT NULL", json!(null)),
        ("NULL IS NULL", json!(true)),
        ("2 BETWEEN 1 AND 3", json!(true)),
        ("1 IN (2,NULL)", json!(null)),
        ("'abc' LIKE 'a%'", json!(true)),
        ("'a' || 'b'", json!("ab")),
        ("DATE '2024-01-01' + 1", json!("2024-01-02")),
    ] {
        let sql = format!("SELECT {expr} AS v");
        assert_eq!(
            engine
                .query("p", &sql, &json!({}))
                .unwrap_or_else(|e| panic!("{expr}: {e}"))
                .rows[0]["v"],
            expected,
            "{expr}"
        );
    }
}

#[test]
fn unicode_inputs() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for sql in [
        "SELECT 'שלום' LIKE ANY ('ש%') AS v",
        "SELECT JSON '{\"é\":1}'['é'] AS v",
    ] {
        assert!(engine.query("p", sql, &json!({})).is_ok(), "{sql}");
    }
}
