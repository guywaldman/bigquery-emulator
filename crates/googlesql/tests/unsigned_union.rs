#[test]
fn uint64_union_coerces_only_nonnegative_literals() {
    let (sql, _) = googlesql::translate(
        "p",
        None,
        "SELECT CAST(NULL AS UINT64) AS x UNION ALL SELECT 3",
    )
    .unwrap();
    assert!(sql.contains("CAST(CAST(3 AS BIGINT) AS UINT64)"), "{sql}");
    let (sql, _) = googlesql::translate(
        "p",
        None,
        "SELECT CAST(NULL AS UINT64) AS x UNION ALL SELECT -3",
    )
    .unwrap();
    assert_eq!(sql.matches("AS UINT64)").count(), 1, "{sql}");
    let (sql, _) = googlesql::translate(
        "p",
        None,
        "SELECT CAST(NULL AS UINT64) AS x UNION ALL SELECT 18446744073709551615",
    )
    .unwrap();
    assert!(
        sql.contains("CAST(18446744073709551615 AS UINT64)"),
        "{sql}"
    );
    let (sql, _) = googlesql::translate(
        "p",
        None,
        "SELECT CAST(NULL AS UINT64) AS x UNION ALL SELECT 18446744073709551616",
    )
    .unwrap();
    assert_eq!(sql.matches("AS UINT64)").count(), 1, "{sql}");
    let (sql, _) = googlesql::translate(
        "p",
        None,
        "SELECT CAST(NULL AS UINT64) AS x UNION ALL SELECT CAST(3 AS INT64)",
    )
    .unwrap();
    assert_eq!(sql.matches("AS UINT64)").count(), 1, "{sql}");
}
