use bq_engine::cacheable_query;

#[test]
fn cache_eligibility_excludes_tables_volatile_calls_and_unknown_functions() {
    assert!(cacheable_query(
        "SELECT x, REPEAT('x', 10) FROM UNNEST(GENERATE_ARRAY(1, 5)) x ORDER BY x"
    ));
    for sql in [
        "SELECT RAND()",
        "SELECT NEW_UUID()",
        "SELECT CURRENT_TIMESTAMP()",
        "SELECT custom.fn(1)",
        "SELECT * FROM unnest",
        "SELECT * FROM `p.d.t`",
        "SELECT * FROM UNNEST([1]) x, `p.d.t`",
        "SELECT * FROM UNNEST(ARRAY(SELECT x FROM UNNEST([1]) x)) a, `p.d.t`",
        "SELECT * FROM UNNEST([1]) x JOIN `p.d.t` ON true",
        "SELECT 1 UNION ALL SELECT 2",
    ] {
        assert!(!cacheable_query(sql), "{sql}");
    }
}
