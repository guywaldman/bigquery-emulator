use googlesql::{Parameter, translate, translate_typed};

#[test]
fn rejects_invalid_sql_constructs() {
    for sql in [
        "SELECT /*",
        "SELECT 'unterminated",
        "SELECT @",
        "SELECT SAFE_DIVIDE(1)",
        "SELECT TIMESTAMP_DIFF(TIMESTAMP '2020-01-01', TIMESTAMP '2020-01-01', MONTH)",
        r#"SELECT TIMESTAMP "2024-01-01 00:00:00.1234567+00""#,
        "SELECT x IN UNNEST(1, 2)",
        "CREATE INDEX idx ON d.t",
        "CREATE INDEX idx ON d.t (a.b)",
        "CREATE INDEX idx ON t (a)",
    ] {
        assert!(translate("p", None, sql).is_err(), "{sql}");
    }
}

#[test]
fn parameters_preserve_order_and_types() {
    assert!(translate("p", None, "SELECT @x, ?").is_err());
    let (sql, parameters) = translate_typed("p", None, "SELECT @x, @y, @x", &|p| {
        Ok(matches!(p, Parameter::Named(_)).then(|| "INT64".into()))
    })
    .unwrap();
    assert_eq!(
        parameters,
        [
            Parameter::Named("x".into()),
            Parameter::Named("y".into()),
            Parameter::Named("x".into())
        ]
    );
    assert_eq!(sql.matches('?').count(), 3);
}

#[test]
fn index_names_are_table_scoped() {
    let (sql, _) = translate("p", None, "CREATE SEARCH INDEX idx ON d.t (a, b)").unwrap();
    assert!(sql.contains("idx:t"));
    assert!(sql.contains("\"a\", \"b\""));
}

#[test]
fn timestamp_literals_reject_submicroseconds() {
    assert!(
        translate(
            "p",
            None,
            "SELECT TIMESTAMP '2024-01-01 00:00:00.1234567+00'"
        )
        .is_err()
    );
    assert!(
        translate(
            "p",
            None,
            "SELECT TIMESTAMP '2024-01-01 00:00:00.123456+00'"
        )
        .is_ok()
    );
}

#[test]
fn interval_comment_is_preserved() {
    let sql = "SELECT DATE_ADD(DATE '2020-01-01', INTERVAL -- comment\n 1 DAY)";
    let (rewritten, _) = translate("p", None, sql).unwrap();
    assert!(rewritten.contains("-- comment"));
}

#[test]
fn merge_into_is_optional_and_comments_are_preserved() {
    for sql in [
        "MERGE `p.d.t` t USING `p.d.s` s ON TRUE WHEN MATCHED THEN DELETE",
        "MERGE /* c */ INTO `p.d.t` t USING `p.d.s` s ON TRUE WHEN MATCHED THEN DELETE",
    ] {
        let (rewritten, _) = translate("p", None, sql).unwrap();
        assert!(rewritten.contains("INTO"));
        assert!(rewritten.contains("\"bq_70_64\".\"t\""));
        assert_eq!(rewritten.matches("INTO").count(), 1);
    }
}

#[test]
fn translates_nested_ctes_quoted_aliases_and_functions() {
    for sql in [
        "WITH `x`(a) AS (SELECT 1), y AS (SELECT a FROM `x`) SELECT * FROM y JOIN `p.d.t` AS `t` ON TRUE",
        "WITH x AS (SELECT 1) SELECT * FROM (WITH x AS (SELECT 2) SELECT * FROM x) JOIN x ON TRUE",
        "SELECT 1 IN UNNEST([1,2]), 1 NOT IN UNNEST([3,4])",
        "SELECT 'abc' LIKE ANY UNNEST(['a%', 'b%']), 'abc' NOT LIKE ALL ('x%', 'z%')",
        "SELECT SAFE_MULTIPLY(1, 2), SAFE_SUBTRACT(4, 3), REGEXP_REPLACE('a', 'a', 'b')",
        "SELECT DATE_DIFF(DATE '2020-01-01', DATE '2019-01-01', WEEK(TUESDAY)), DATE_TRUNC(DATE '2020-01-01', ISOWEEK)",
        "SELECT ARRAY_AGG(DISTINCT x ORDER BY x), STRING_AGG(DISTINCT CAST(x AS STRING), ',') FROM UNNEST([1,2]) x",
        "SELECT ST_ASGEOJSON(ST_GEOGPOINT(1,2)), LAX_INT64(JSON '1')",
        "SELECT arr[OFFSET(0)], arr[SAFE_OFFSET(1)], arr[ORDINAL(1)], arr[SAFE_ORDINAL(3)] FROM `p.d.t`",
        "SELECT * FROM `p.d.t` AS `alias` WHERE `alias`.x = @x",
        "SELECT STRUCT(1 AS `field-name`).`field-name`",
    ] {
        assert!(translate("p", Some("d"), sql).is_ok(), "{sql}");
    }
}

#[test]
fn rejects_invalid_struct_and_quantifiers() {
    for sql in [
        "SELECT STRUCT(1 AS a)[SAFE_OFFSET(0)]",
        "SELECT STRUCT(1 AS a)[OFFSET(x)]",
        "SELECT STRUCT(1 AS bad-name)",
        "SELECT STRUCT(1 AS ``)",
        "SELECT 'x' LIKE ANY UNNEST(1, 2)",
        "SELECT ARRAY_AGG(x ORDER BY x) OVER ()",
        "SELECT STRING_AGG(DISTINCT x) OVER ()",
    ] {
        assert!(translate("p", None, sql).is_err(), "{sql}");
    }
}

#[test]
fn rewrites_explicit_structured_comparisons_and_subscripts() {
    let (sql, _) = translate(
        "p",
        None,
        "SELECT STRUCT(1 AS x) = STRUCT(2 AS y), JSON '[1]' <> JSON '[2]', a[0] FROM t",
    )
    .unwrap();
    assert!(
        sql.contains("bq_internal.\"eq\"(struct_pack(x := CAST(1 AS BIGINT)), struct_pack(y := CAST(2 AS BIGINT)))"),
        "{sql}"
    );
    assert!(
        sql.contains("NOT bq_internal.\"eq\"(JSON '[1]', JSON '[2]')"),
        "{sql}"
    );
    assert!(
        sql.contains("bq_internal.\"subscript\"(a, CAST(0 AS BIGINT))"),
        "{sql}"
    );
}

#[test]
fn scalar_literal_predicate_stays_native_for_index_scan() {
    let (sql, _) = translate("p", Some("d"), "SELECT id FROM t WHERE id = 42").unwrap();
    assert!(
        sql.contains("bq_internal.\"eq\"(id, CAST(42 AS BIGINT))"),
        "{sql}"
    );
}

#[test]
fn addition_accepts_an_untyped_null() {
    for sql in ["SELECT 1 + NULL", "SELECT NULL + 1"] {
        assert!(translate("p", None, sql).is_ok());
    }
    translate("p", None, "SELECT 1 + CAST(NULL AS INT64), @null + 1").unwrap();
}

#[test]
fn typed_literals_are_not_partially_rewritten() {
    for sql in [
        "SELECT @d = DATE '2024-01-01'",
        "SELECT DATE '2024-01-01' = @d",
        "SELECT @d = DATETIME '2024-01-01 00:00:00'",
        "SELECT TIME '12:00:00' = @d",
        "SELECT @d = INTERVAL 1 DAY",
    ] {
        let (rewritten, _) = translate("p", None, sql).unwrap();
        assert!(!rewritten.contains("bq_internal.\"eq\""), "{rewritten}");
    }
}

#[test]
fn structured_type_parameters_are_not_comparisons() {
    let (sql, _) = translate("p", None, "SELECT CAST(NULL AS STRUCT<x INT64>)").unwrap();
    assert!(!sql.contains("bq_internal.\"lt\""), "{sql}");
}

#[test]
fn aggregate_comparisons_preserve_parameter_occurrences() {
    for sql in ["SELECT SUM(@n) > 2", "SELECT 2 < SUM(@n)"] {
        let (rewritten, parameters) = translate("p", None, sql).unwrap();
        assert_eq!(parameters.len(), 1, "{rewritten}");
        assert_eq!(rewritten.matches('?').count(), 1, "{rewritten}");
        assert!(rewritten.contains("aggregate_gt"), "{rewritten}");
    }
}

#[test]
fn quoted_named_parameter() {
    let (sql, params) = translate("p", None, "SELECT @`boolval`").unwrap();
    assert_eq!(sql, "SELECT ?");
    assert_eq!(params, vec![Parameter::Named("boolval".into())]);
}

#[test]
fn escaped_backtick_parameter() {
    let (sql, params) = translate("p", None, r#"SELECT @`a "very" weird \`name\``"#).unwrap();
    assert_eq!(sql, "SELECT ?");
    assert_eq!(
        params,
        vec![Parameter::Named("a \"very\" weird `name`".into())]
    );
}
