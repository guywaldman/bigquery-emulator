use bq_engine::Engine;
use serde_json::json;

#[test]
fn multi_branch_merge_is_ordered_and_replay_safe_in_script() {
    let e = Engine::open(None).unwrap();
    let merge = "MERGE t AS target USING (SELECT 1 AS k,-1 AS v UNION ALL SELECT 2,99 UNION ALL SELECT 4,40) AS source ON target.k=source.k WHEN MATCHED AND source.v<0 THEN DELETE WHEN MATCHED AND source.v>0 THEN UPDATE SET v=source.v WHEN NOT MATCHED AND source.v>0 THEN INSERT(k,v) VALUES(source.k,source.v)";
    let sql = format!(
        "CREATE TEMP TABLE t(k INT64,v INT64); INSERT INTO t VALUES(1,10),(2,20),(3,30); {merge}; {merge}; SELECT k,v FROM t ORDER BY k;"
    );
    let r = e
        .query("p", &sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        r.rows,
        vec![
            json!({"k":2,"v":99}),
            json!({"k":3,"v":30}),
            json!({"k":4,"v":40})
        ]
    );
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    let first_match = "CREATE TEMP TABLE u(k INT64,v INT64); INSERT INTO u VALUES(1,10); MERGE u AS t USING (SELECT 1 AS k,9 AS v) s ON t.k=s.k WHEN MATCHED AND s.v>0 THEN UPDATE SET v=s.v WHEN MATCHED THEN DELETE; SELECT k,v FROM u;";
    let r = e.query("p", first_match, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"k":1,"v":9})]);
}

#[test]
fn multi_branch_merge_is_ordered_and_replay_safe_standalone() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE p.d.t (k INT64,v INT64)", &json!({}))
        .unwrap();
    e.query(
        "p",
        "INSERT INTO p.d.t VALUES(1,10),(2,20),(3,30)",
        &json!({}),
    )
    .unwrap();
    let merge = "MERGE p.d.t AS target USING (SELECT 1 AS k,-1 AS v UNION ALL SELECT 2,99 UNION ALL SELECT 4,40) AS source ON target.k=source.k WHEN MATCHED AND source.v<0 THEN DELETE WHEN MATCHED AND source.v>0 THEN UPDATE SET v=source.v WHEN NOT MATCHED AND source.v>0 THEN INSERT(k,v) VALUES(source.k,source.v)";
    for _ in 0..2 {
        e.query("p", merge, &json!({})).unwrap();
    }
    let r = e
        .query("p", "SELECT k,v FROM p.d.t ORDER BY k", &json!({}))
        .unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"k":2,"v":99}),
            json!({"k":3,"v":30}),
            json!({"k":4,"v":40})
        ]
    );
}
