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
    let result = e
        .query(
            "p",
            "DECLARE x INT64 DEFAULT 1; ALTER TABLE p.d.persist ADD COLUMN b INT64; SELECT x;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"x":1})]);
    let table = e.get_table("p", "d", "persist").unwrap();
    assert_eq!(table["schema"]["fields"][1]["name"], "b");
    assert_eq!(table["schema"]["fields"][1]["type"], "INTEGER");
    e.query("p", "CREATE TABLE p.d.shadow (a INT64)", &json!({}))
        .unwrap();
    e.query("p", "INSERT INTO p.d.shadow VALUES(99)", &json!({}))
        .unwrap();
    let config = json!({"defaultDataset":{"projectId":"p","datasetId":"d"}});
    let sql = "CREATE TEMP TABLE shadow(a INT64); INSERT INTO shadow VALUES(3); ALTER TABLE _SESSION.shadow ADD COLUMN b INT64; SELECT s.a,p.a AS persistent,s.b FROM shadow s CROSS JOIN p.d.shadow p;";
    let r = e.query("p", sql, &config).unwrap();
    assert_eq!(r.rows, vec![json!({"a":3,"persistent":99,"b":null})]);
    let sql = "CREATE TEMP TABLE test(a INT64); INSERT INTO test VALUES(7); SELECT a, 'literal __bq_temp_ref_1_0' AS text FROM test;";
    let r = e.query("p", sql, &config).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":7,"text":"literal __bq_temp_ref_1_0"})]
    );
    e.create_dataset("other", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("other", "CREATE TABLE other.d.base (a INT64)", &json!({}))
        .unwrap();
    e.query("other", "INSERT INTO other.d.base VALUES(11)", &json!({}))
        .unwrap();
    let config = json!({"defaultDataset":{"projectId":"other","datasetId":"d"}});
    let r = e.query("p", "CREATE TEMP TABLE test(a INT64); INSERT INTO test VALUES(7); SELECT t.a AS temp_value,b.a AS persistent_value FROM test t CROSS JOIN base b;", &config).unwrap();
    assert_eq!(r.rows, vec![json!({"temp_value":7,"persistent_value":11})]);
    let config = json!({"defaultDataset":{"projectId":"p","datasetId":"d"}});
    let r = e.query("p", "DECLARE d DATE DEFAULT DATE '2024-02-17'; CREATE TEMP TABLE d(x INT64); SELECT EXTRACT(DAY FROM d) AS v;", &config).unwrap();
    assert_eq!(r.rows, vec![json!({"v":17})]);
    let r = e.query("p", "CREATE TEMP TABLE shadow(a INT64); INSERT INTO shadow VALUES(3); WITH shadow AS (SELECT 8 AS a) SELECT a FROM shadow;", &config).unwrap();
    assert_eq!(r.rows, vec![json!({"a":8})]);
    let r = e.query("p", "CREATE TEMP TABLE shadow(a INT64); INSERT INTO shadow VALUES(3); WITH shadow AS (SELECT 8 AS a) SELECT a FROM _SESSION.shadow;", &config).unwrap();
    assert_eq!(r.rows, vec![json!({"a":3})]);
    let r = e.query("p", "CREATE TEMP TABLE shadow(a INT64); INSERT INTO shadow VALUES(3); WITH shadow AS (SELECT 8 AS a) SELECT a FROM _SESSION.shadow;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":3})]);
    let config = json!({"defaultDataset":{"projectId":"p","datasetId":"d"}});
    let r = e.query("p", "CREATE TEMP TABLE shadow(a INT64); INSERT INTO shadow VALUES(3); WITH outer_cte AS (WITH shadow AS (SELECT 8 AS a) SELECT a FROM shadow) SELECT a FROM shadow;", &config).unwrap();
    assert_eq!(r.rows, vec![json!({"a":3})]);
}
