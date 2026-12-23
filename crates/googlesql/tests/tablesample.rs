#[test]
fn sampling_preserves_literal_syntax_and_unnest_boundary() {
    let sql = "SELECT COUNT(*) FROM (SELECT * FROM UNNEST(GENERATE_ARRAY(1, 50))) TABLESAMPLE BERNOULLI(95.5 PERCENT)";
    let (out, _) = googlesql::translate("p", None, sql).unwrap();
    assert!(out.contains("TABLESAMPLE BERNOULLI(95.5 PERCENT)"), "{out}");
    let (out, _) = googlesql::translate("p", None, "SELECT bernoulli(1)").unwrap();
    assert!(out.contains("CAST(1 AS BIGINT)"), "{out}");
}
