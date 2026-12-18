#[test]
fn unresolved_grouping_ordinals_and_alias_collisions_are_not_rewritten() {
    for sql in [
        "SELECT a, COALESCE(a, 1) AS n FROM t GROUP BY GROUPING SETS(a, 2)",
        "SELECT b AS a, a+1 FROM t GROUP BY GROUPING SETS(a, a+1)",
    ] {
        let (translated, _) = googlesql::translate("p", Some("d"), sql).unwrap();
        assert!(!translated.contains("__bq_group_value"), "{translated}");
    }
}
