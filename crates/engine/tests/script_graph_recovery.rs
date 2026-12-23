use bq_engine::Engine;
use serde_json::json;

#[test]
fn graph_iteration_preserves_script_state_and_alias() {
    let e = Engine::open(None).unwrap();
    let sql = "DECLARE frontier ARRAY<INT64> DEFAULT [1]; DECLARE iterations INT64 DEFAULT 0; CREATE TEMP TABLE edges(src INT64,dst INT64); INSERT INTO edges VALUES(1,2),(2,3); WHILE ARRAY_LENGTH(frontier)>0 AND iterations<4 DO SET frontier=ARRAY(SELECT dst FROM edges WHERE src IN UNNEST(frontier)); SET iterations=iterations+1; END WHILE; SELECT STRUCT(iterations AS iterations,ARRAY_LENGTH(frontier) AS remaining) AS result;";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        r.rows,
        vec![json!({"result":{"iterations":3,"remaining":0}})]
    );
}

#[test]
fn transaction_exception_recovers_variable_and_table_state() {
    let e = Engine::open(None).unwrap();
    let sql = "DECLARE recovered INT64 DEFAULT 0; CREATE TEMP TABLE t(x INT64); INSERT INTO t VALUES(1); BEGIN BEGIN TRANSACTION; UPDATE t SET x=9 WHERE TRUE; SELECT ERROR('abort'); EXCEPTION WHEN ERROR THEN ROLLBACK TRANSACTION; SET recovered=1; END; SELECT recovered AS recovered,x FROM t;";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows, vec![json!({"recovered":1,"x":1})]);
}
