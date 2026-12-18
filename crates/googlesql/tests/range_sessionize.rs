use googlesql::translate;

#[test]
fn validates_sessionize_arguments_and_ignores_literals() {
    assert!(translate("p", None, "SELECT 'RANGE_SESSIONIZE(TABLE x, y, z)'").is_ok());
    for sql in [
        "SELECT * FROM RANGE_SESSIONIZE(TABLE x, '\'', [])",
        "SELECT * FROM RANGE_SESSIONIZE(TABLE x, 'r', [], 'BAD')",
        "SELECT * FROM RANGE_SESSIONIZE(TABLE x WHERE TRUE, 'r', [])",
        "SELECT * FROM RANGE_SESSIONIZE(TABLE x, 'r', ['a-b'])",
    ] {
        assert!(translate("p", None, sql).is_err(), "{sql}");
    }
}
