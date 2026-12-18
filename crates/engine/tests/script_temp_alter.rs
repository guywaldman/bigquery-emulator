use bq_engine::Engine;
use serde_json::json;

#[test]
fn script_alters_temporary_table_columns() {
    let e = Engine::open(None).unwrap();
    let sql = "CREATE TEMP TABLE t (a INT64); INSERT INTO t VALUES(42); ALTER TABLE t ADD COLUMN b STRING; ALTER TABLE t RENAME COLUMN a TO c; ALTER TABLE t DROP COLUMN b; SELECT c FROM t;";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows, vec![json!({"c":42})]);
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    let sql = "CREATE TEMP TABLE q (a INT64); INSERT INTO q VALUES(7); ALTER TABLE _SESSION.q ADD COLUMN b INT64; SELECT a,b FROM _SESSION.q;";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":7,"b":null})]);
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE p.d.persist (a INT64)", &json!({}))
        .unwrap();
    assert!(
        e.query(
            "p",
            "DECLARE x INT64 DEFAULT 1; ALTER TABLE p.d.persist ADD COLUMN b INT64; SELECT x;",
            &json!({})
        )
        .is_err()
    );
}
