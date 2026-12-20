#[test]
fn uint64_union_coerces_only_nonnegative_literals() {
    let translated = |value: &str| {
        googlesql::translate(
            "p",
            None,
            &format!("SELECT CAST(NULL AS UINT64) AS x UNION ALL SELECT {value}"),
        )
        .unwrap()
        .0
    };
    for value in ["3", "18446744073709551615"] {
        let sql = translated(value);
        assert_eq!(sql.matches("AS UBIGINT)").count(), 2, "{sql}");
        assert!(sql.contains(value), "{sql}");
    }
    for value in ["-3", "18446744073709551616", "CAST(3 AS INT64)"] {
        let sql = translated(value);
        assert_eq!(sql.matches("AS UBIGINT)").count(), 1, "{sql}");
    }
}
