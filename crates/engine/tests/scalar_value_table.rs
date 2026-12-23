use bq_engine::Engine;
use serde_json::json;

#[test]
fn scalar_value_table_alias_binds_to_its_value() {
    let e = Engine::open(None).unwrap();
    for sql in [
        "SELECT SUM(v) AS result FROM (SELECT AS VALUE 42) v",
        "SELECT SUM(v) AS result FROM (SELECT AS VALUE 42) AS v",
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows, vec![json!({"result":42})]);
        assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    }
    let r = e
        .query(
            "p",
            "WITH t AS (SELECT AS VALUE 42) SELECT * FROM t",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows.len(), 1);
    assert_ne!(r.schema["fields"][0]["name"], "SELECT");
}
