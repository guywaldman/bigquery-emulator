use bq_engine::Engine;
use serde_json::json;

#[test]
fn bignumeric_table_roundtrip() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"BIGNUMERIC"}]}})).unwrap();
    let n = "12345678901234567890123456789012345678.12345678901234567890123456789012345678";
    engine.insert("p", "d", "t", &[json!({"n":n})]).unwrap();
    assert!(engine.insert("p", "d", "t", &[json!({"n":"bad"})]).is_err());
    let result = engine
        .query("p", "SELECT n FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(result.rows[0]["n"]["__bq_bignumeric"], n);
    engine
        .write_job_rows("p", "d", "copy", &result.schema, &result.rows, &json!({}))
        .unwrap();
    assert_eq!(
        engine.read_table("p", "d", "copy", 0, 10).unwrap().rows[0]["n"]["__bq_bignumeric"],
        n
    );
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().rows[0]["n"]["__bq_bignumeric"],
        n
    );
}

#[test]
fn nested_bignumeric_insert() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"items","type":"BIGNUMERIC","mode":"REPEATED"},{"name":"r","type":"RECORD","fields":[{"name":"n","type":"BIGNUMERIC"}]}]}})).unwrap();
    engine
        .insert(
            "p",
            "d",
            "t",
            &[json!({"items":["1.1234567890123456789"],"r":{"n":"2.1234567890123456789"}})],
        )
        .unwrap();
    assert!(
        engine
            .insert("p", "d", "t", &[json!({"items":["bad"]})])
            .is_err()
    );
}

#[test]
fn nested_bignumeric_sql_insert_is_positional() {
    let engine = Engine::open(None).unwrap();
    let sql = "CREATE TEMP TABLE t (s STRUCT<n BIGNUMERIC,v INT64>); INSERT INTO t VALUES (STRUCT(BIGNUMERIC '1.25' AS v,3 AS n)), (STRUCT(2,4)); SELECT CAST(s.n AS STRING) AS n,s.v FROM t ORDER BY s.v;";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"n":"1.25","v":3}), json!({"n":"2","v":4})]
    );
    let sql = "CREATE TEMP TABLE t (s STRUCT<n BIGNUMERIC,v INT64>); INSERT INTO t VALUES (STRUCT(BIGNUMERIC '1' AS n,2 AS v)); BEGIN INSERT INTO t VALUES (STRUCT(BIGNUMERIC '3',4,5)); EXCEPTION WHEN ERROR THEN SELECT 1; END; SELECT COUNT(*) AS n FROM t;";
    assert_eq!(
        engine.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":1})]
    );
}

#[test]
fn bignumeric_schema_survives_restart() {
    let path = std::env::temp_dir().join(format!("bq-bignumeric-{}.duckdb", std::process::id()));
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"BIGNUMERIC"}]}})).unwrap();
        engine
            .insert(
                "p",
                "d",
                "t",
                &[json!({"n":"100000000000000000000.00000000000000000001"})],
            )
            .unwrap();
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        assert_eq!(
            engine.get_table("p", "d", "t").unwrap()["schema"]["fields"][0]["type"],
            "BIGNUMERIC"
        );
        let result = engine.query("p", "SELECT n FROM `p.d.t` WHERE n = BIGNUMERIC '100000000000000000000.00000000000000000001'", &json!({})).unwrap();
        assert_eq!(result.rows.len(), 1);
    }
    std::fs::remove_file(path).unwrap();
}
