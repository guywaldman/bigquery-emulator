#[test]
fn interval_extract_does_not_treat_source_as_table() {
    let (sql, _) = googlesql::translate(
        "p",
        None,
        "SELECT EXTRACT(HOUR FROM duration) AS h FROM `p.d.typed` WHERE bytes IS NULL",
    )
    .unwrap();
    assert!(sql.contains("EXTRACT(HOUR FROM bq_internal.\"utc_civil\"(duration))"));
    assert!(sql.contains("\"bq_70_64\".\"typed\""));
}
