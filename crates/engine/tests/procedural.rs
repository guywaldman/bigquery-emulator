use bq_engine::Engine;
use serde_json::json;

#[test]
fn script_scopes_errors_and_binding_are_safe() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("DECLARE x INT64 DEFAULT 9; SELECT x FROM UNNEST([2]) x;", 2),
        ("DECLARE x INT64 DEFAULT 1; -- ;\n SELECT x;", 1),
        (
            "DECLARE x INT64 DEFAULT 1; BEGIN SET x='bad'; EXCEPTION WHEN ERROR THEN SELECT x; END;",
            1,
        ),
        (
            "DECLARE x INT64 DEFAULT 1; DECLARE y INT64 DEFAULT 2; SET (x,y)=(y,x); SELECT x*10+y;",
            21,
        ),
    ] {
        let result = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|error| panic!("{sql}: {error}"));
        assert_eq!(
            result.rows[0].as_object().unwrap().values().next().unwrap(),
            expected,
            "{sql}"
        );
    }
    for sql in [
        "DECLARE x INT64; DECLARE x INT64; SELECT x;",
        "BEGIN DECLARE y INT64 DEFAULT 1; END; SELECT y;",
        "DECLARE x INT64 DEFAULT 1; EXECUTE IMMEDIATE \"SELECT x\";",
        "EXECUTE IMMEDIATE \"COPY (SELECT 1) TO '/tmp/escape'\";",
        "CREATE TABLE secret(a INT64); SELECT 1;",
        "LOOP END LOOP; SELECT 1;",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
    let deep = format!("{}SELECT 1;{}", "BEGIN ".repeat(51), " END;".repeat(51));
    assert!(e.query("p", &deep, &json!({})).is_err());
    let text = e
        .query(
            "p",
            "EXECUTE IMMEDIATE \"SELECT @v\" USING \"x'; DROP TABLE t; --\" AS v;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        text.rows[0].as_object().unwrap().values().next().unwrap(),
        "x'; DROP TABLE t; --"
    );
}

#[test]
fn script_persistent_ddl_and_dml_survive_later_failure() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let result = engine.query("p", "CREATE TABLE `p.d.cycle` (id INT64); INSERT INTO `p.d.cycle` VALUES (42); SELECT * FROM missing", &json!({}));
    assert!(result.is_err());
    let rows = engine
        .query("p", "SELECT id FROM `p.d.cycle`", &json!({}))
        .unwrap();
    assert_eq!(rows.rows, vec![json!({"id":42})]);
}

#[test]
fn script_persistent_ddl_with_variables() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let result = engine.query("p", "DECLARE n INT64 DEFAULT 42; CREATE TABLE d.script_vars AS SELECT n AS value; SELECT value FROM d.script_vars;", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"value":42})]);
    let typed = engine.query("p", "DECLARE n INT64 DEFAULT 9; CREATE TABLE d.typed_vars (value INT64) AS SELECT n; SELECT value FROM d.typed_vars;", &json!({})).unwrap();
    assert_eq!(typed.rows, vec![json!({"value":9})]);
    assert_eq!(
        engine
            .query("p", "SELECT value FROM d.script_vars", &json!({}))
            .unwrap()
            .rows,
        result.rows
    );
    assert!(
        engine
            .query(
                "p",
                "BEGIN TRANSACTION; CREATE TABLE d.forbidden (n INT64); COMMIT TRANSACTION;",
                &json!({})
            )
            .is_err()
    );
    assert!(engine.get_table("p", "d", "forbidden").is_err());
    let result = engine.query("p", "DECLARE n INT64 DEFAULT 7; CREATE TABLE d.lifecycle (id INT64); ALTER TABLE d.lifecycle ADD COLUMN amount INT64; INSERT INTO d.lifecycle (id, amount) VALUES (1,n); UPDATE d.lifecycle SET amount=amount+n WHERE id=1; SELECT amount FROM d.lifecycle; DROP TABLE d.lifecycle;", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"amount":14})]);
    assert!(engine.get_table("p", "d", "lifecycle").is_err());
    assert!(engine.query("p", "BEGIN TRANSACTION; ALTER TABLE d.typed_vars ADD COLUMN x INT64; COMMIT TRANSACTION;", &json!({})).is_err());
    assert!(
        engine
            .query(
                "p",
                "BEGIN TRANSACTION; DROP TABLE d.typed_vars; COMMIT TRANSACTION;",
                &json!({})
            )
            .is_err()
    );
    assert!(engine.get_table("p", "d", "typed_vars").is_ok());
    engine
        .query("p", "CREATE TABLE d.shadow (n INT64);", &json!({}))
        .unwrap();
    let config = json!({"defaultDataset":{"datasetId":"d"}});
    engine
        .query(
            "p",
            "CREATE TEMP TABLE shadow AS SELECT 1 AS n; DROP TABLE shadow; SELECT 1;",
            &config,
        )
        .unwrap();
    assert!(engine.get_table("p", "d", "shadow").is_ok());
    engine
        .query("p", "DROP TABLE IF EXISTS d.missing; SELECT 1;", &config)
        .unwrap();
}

#[test]
fn stored_procedure_parameters_and_lifecycle() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let query = |sql| engine.query("p", sql, &json!({}));
    query("CREATE PROCEDURE d.bump(IN x INT64, INOUT n INT64, OUT doubled INT64) BEGIN SET n=n+x; SET doubled=n*2; END").unwrap();
    let result = query("DECLARE n INT64 DEFAULT 2; DECLARE doubled INT64; CALL d.bump(5,n,doubled); SELECT n AS n,doubled AS doubled;").unwrap();
    assert_eq!(result.rows, vec![json!({"n":7,"doubled":14})]);
    assert_eq!(
        engine.get_routine("p", "d", "bump").unwrap()["routineType"],
        "PROCEDURE"
    );
    assert!(query("CALL d.bump(1, 2, 3)").is_err());
    assert!(query("CALL d.bump(1)").is_err());
    assert!(query("DECLARE n INT64; CALL d.bump(1,n,n);").is_err());
    assert!(query("DECLARE n INT64; DECLARE z INT64; CALL d.bump(1,'n',z);").is_err());
    assert!(query("DECLARE n STRING; DECLARE z INT64; CALL d.bump(1,n,z);").is_err());
    assert!(query("DECLARE n INT64; DECLARE z INT64; CALL d.bump('1',n,z);").is_err());
    assert!(query("DECLARE n INT64; DECLARE z INT64; CALL d.bump(1.5,n,z);").is_err());
    query("CREATE OR REPLACE PROCEDURE d.bump(IN x INT64, INOUT n INT64, OUT doubled INT64) BEGIN SET n=x; SET doubled=0; END").unwrap();
    let result = query("DECLARE n INT64; DECLARE doubled INT64; CALL d.bump(9,n,doubled); SELECT n AS n,doubled AS doubled;").unwrap();
    assert_eq!(result.rows, vec![json!({"n":9,"doubled":0})]);
    query("CREATE PROCEDURE d.array_arg(IN a ARRAY<INT64>, OUT n INT64) BEGIN SET n=ARRAY_LENGTH(a); END").unwrap();
    let result = query("DECLARE n INT64; CALL d.array_arg([1,2,3],n); SELECT n;").unwrap();
    assert_eq!(result.rows, vec![json!({"n":3})]);
    query("DROP PROCEDURE d.bump").unwrap();
    assert!(query("DROP PROCEDURE d.bump").is_err());
    query("DROP PROCEDURE IF EXISTS d.bump").unwrap();
    assert!(query("CALL d.bump(1, 2, 3)").is_err());
}

#[test]
fn stored_procedures_persist_and_bound_recursion() {
    let path = std::env::temp_dir().join(format!(
        "bq-procedure-{}-{}.duckdb",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let engine = Engine::open(Some(&path)).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.query("p", "CREATE PROCEDURE d.down(INOUT n INT64) BEGIN IF n > 0 THEN SET n=n-1; CALL d.down(n); END IF; END", &json!({})).unwrap();
        engine
            .query(
                "p",
                "CREATE PROCEDURE d.stop(OUT n INT64) BEGIN SET n=5; RETURN; SET n=9; END",
                &json!({}),
            )
            .unwrap();
    }
    let engine = Engine::open(Some(&path)).unwrap();
    let result = engine
        .query(
            "p",
            "DECLARE n INT64 DEFAULT 3; CALL d.down(n); SELECT n AS n;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"n":0})]);
    let result = engine
        .query(
            "p",
            "DECLARE n INT64; CALL d.stop(n); SELECT n AS n;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows, vec![json!({"n":5})]);
    assert!(
        engine
            .query(
                "p",
                "DECLARE n INT64 DEFAULT 51; CALL d.down(n);",
                &json!({})
            )
            .is_err()
    );
    drop(engine);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn procedure_scope_temp_tables_and_failed_output() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_session("p", "s1").unwrap();
    engine.create_session("p", "s2").unwrap();
    let c = json!({"__sessionId":"s1"});
    engine
        .query(
            "p",
            "CREATE PROCEDURE d.fail(INOUT n INT64) BEGIN SET n=99; SELECT ERROR('failure'); END",
            &c,
        )
        .unwrap();
    let result = engine.query("p", "DECLARE n INT64 DEFAULT 3; BEGIN CALL d.fail(n); EXCEPTION WHEN ERROR THEN SELECT n; END;", &c).unwrap();
    assert_eq!(result.rows, vec![json!({"n":3})]);
    engine
        .query(
            "p",
            "CREATE PROCEDURE d.make() BEGIN CREATE TEMP TABLE t AS SELECT 42 AS n; END",
            &c,
        )
        .unwrap();
    assert_eq!(
        engine
            .query("p", "CALL d.make(); SELECT n FROM t;", &c)
            .unwrap()
            .rows,
        vec![json!({"n":42})]
    );
    assert!(
        engine
            .query("p", "SELECT n FROM t", &json!({"__sessionId":"s2"}))
            .is_err()
    );
    engine
        .query("p", "DROP TABLE _SESSION.t; SELECT 1;", &c)
        .unwrap();
    assert!(engine.query("p", "SELECT n FROM t", &c).is_err());
    engine.query("p", "CREATE PROCEDURE d.persist(IN n INT64) BEGIN CREATE TABLE d.proc_table (v INT64) AS SELECT n; ALTER TABLE d.proc_table ADD COLUMN x STRING; END", &c).unwrap();
    engine.query("p", "CALL d.persist(42)", &c).unwrap();
    assert_eq!(
        engine
            .query("p", "SELECT v, x FROM d.proc_table", &c)
            .unwrap()
            .rows,
        vec![json!({"v":42,"x":null})]
    );
}

#[test]
fn temp_udf_templated_struct() {
    let engine = Engine::open(None).unwrap();
    let r = engine
        .query(
            "p",
            "CREATE TEMP FUNCTION f(x ANY TYPE) AS (x.a); SELECT f(STRUCT(42 AS a)) AS v;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["v"], 42);
    let r = engine.query("p", "CREATE TEMP FUNCTION f(x ANY TYPE, a ANY TYPE) AS (x.a.x + a); SELECT f(STRUCT(STRUCT(40 AS x) AS a), 2) AS v;", &json!({})).unwrap();
    assert_eq!(r.rows[0]["v"], 42);
    let r = engine.query("p", "CREATE TEMP FUNCTION f(x ANY TYPE) AS (CONCAT('x.x.x', CAST(x.a AS STRING))); SELECT f(STRUCT(42 AS a)) AS v;", &json!({})).unwrap();
    assert_eq!(r.rows[0]["v"], "x.x.x42");
    let r = engine.query("p", "CREATE TEMP FUNCTION f(x ANY TYPE) AS ((SELECT x.a FROM UNNEST([STRUCT(42 AS a)]) AS x)); SELECT f(1) AS v;", &json!({})).unwrap();
    assert_eq!(r.rows[0]["v"], 42);
}

#[test]
fn temp_udf_typed_parameters_and_returns() {
    let engine = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "CREATE TEMP FUNCTION f(x INT64) AS (x+1); SELECT f(41) AS v;",
            json!(42),
        ),
        (
            "CREATE TEMP FUNCTION f(x FLOAT64) RETURNS FLOAT64 AS (x/2); SELECT f(4) AS v;",
            json!(2.0),
        ),
        (
            "CREATE TEMP FUNCTION f(x ARRAY<INT64>) AS (ARRAY_LENGTH(x)); SELECT f([1,2,3]) AS v;",
            json!(3),
        ),
        (
            "CREATE TEMP FUNCTION f(x STRUCT<a INT64>) AS (x.a); SELECT f(STRUCT(42 AS a)) AS v;",
            json!(42),
        ),
    ] {
        let r = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows[0]["v"], expected, "{sql}");
    }
    assert!(
        engine
            .query(
                "p",
                "CREATE TEMP FUNCTION f(x INT64) AS (x); SELECT f('bad');",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "CREATE TEMP FUNCTION f(x INT64) AS (x); SELECT f('41');",
                &json!({})
            )
            .is_err()
    );
    assert!(
        engine
            .query(
                "p",
                "CREATE TEMP FUNCTION f(x ANY TYPE) AS (x.a); SELECT f(STRUCT(1 AS b));",
                &json!({})
            )
            .is_err()
    );
    for sql in [
        "CREATE TEMP FUNCTION f(x INT64) AS (x+1); SELECT f(SUM(x)) AS v FROM UNNEST([20,21]) x;",
        "CREATE TEMP FUNCTION f(x INT64) AS (x+1); SELECT f((SELECT 41)) AS v;",
        "CREATE TEMP FUNCTION f(x INT64) RETURNS INT64 AS ((SELECT x+1)); SELECT f(41) AS v;",
        "CREATE TEMP FUNCTION f(x INT64) AS (x+1); SELECT f(SUM(x) OVER ()) AS v FROM UNNEST([41]) x;",
        "CREATE TEMP FUNCTION f(x ANY TYPE) AS (x.a); SELECT f(STRUCT(42 AS a)) AS v UNION ALL SELECT f(STRUCT(42 AS a, 'x' AS b));",
    ] {
        let r = engine
            .query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert!(r.rows.iter().all(|row| row["v"] == 42));
    }
    let r = engine.query("p", "CREATE TEMP FUNCTION f(x NUMERIC) RETURNS NUMERIC AS (x); SELECT f(NUMERIC '123456789.123456789') AS v;", &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.rows[0]["v"], "123456789.123456789");
}

#[test]
fn temporary_aggregate_function_is_scoped_to_script() {
    let e = bq_engine::Engine::open(None).unwrap();
    let r=e.query("p", "CREATE TEMP AGGREGATE FUNCTION sq(x INT64) AS (SUM(x*x)); SELECT sq(x) AS n FROM UNNEST([1,2,3]) x", &serde_json::json!({})).unwrap();
    assert_eq!(r.rows[0]["n"], 14);
    assert!(
        e.query("p", "SELECT sq(1)", &serde_json::json!({}))
            .is_err()
    );
}

#[test]
fn temporary_aggregate_function_evaluates_arguments_once() {
    let e = bq_engine::Engine::open(None).unwrap();
    let r=e.query("p", "CREATE TEMP AGGREGATE FUNCTION stable(x FLOAT64) AS (SUM(x-x)); SELECT stable(RAND()) AS v FROM UNNEST([1,2,3])", &serde_json::json!({})).unwrap();
    assert_eq!(r.rows[0]["v"], 0.0);
    assert!(
        e.query(
            "p",
            "CREATE TEMP AGGREGATE FUNCTION bad(x INT64) AS (SUM(x) + SUM(x)); SELECT bad(1)",
            &serde_json::json!({})
        )
        .is_err()
    );
    let r=e.query("p", "CREATE TEMP AGGREGATE FUNCTION total(x ANY TYPE) AS (SUM(x)); SELECT total(x) AS n FROM UNNEST([1,2,3]) x", &serde_json::json!({})).unwrap();
    assert_eq!(r.rows[0]["n"], 6);
}

#[test]
fn temporary_aggregate_functions_follow_session_lifetime() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_session("p", "one").unwrap();
    e.create_session("p", "two").unwrap();
    let one = serde_json::json!({"__sessionId":"one"});
    let two = serde_json::json!({"__sessionId":"two"});
    e.query(
        "p",
        "CREATE TEMP AGGREGATE FUNCTION total(x INT64) AS (SUM(x))",
        &one,
    )
    .unwrap();
    assert_eq!(
        e.query("p", "SELECT total(x) AS n FROM UNNEST([1,2]) x", &one)
            .unwrap()
            .rows[0]["n"],
        3
    );
    assert!(
        e.query("p", "SELECT total(x) FROM UNNEST([1]) x", &two)
            .is_err()
    );
}

#[test]
fn temporary_nullary_aggregate_counts_rows() {
    let e = bq_engine::Engine::open(None).unwrap();
    let r=e.query("p", "CREATE TEMP AGGREGATE FUNCTION c() AS (COUNT(*)); SELECT c() AS n FROM UNNEST([1,2,3]) x", &serde_json::json!({})).unwrap();
    assert_eq!(r.rows[0]["n"], 3);
}

#[test]
fn temporary_aggregate_validates_unused_typed_arguments() {
    let e = bq_engine::Engine::open(None).unwrap();
    assert!(e.query("p", "CREATE TEMP AGGREGATE FUNCTION n(x INT64) AS (COUNT(*)); SELECT n(x) FROM UNNEST(['invalid']) x", &serde_json::json!({})).is_err());
    let r=e.query("p", "CREATE TEMP AGGREGATE FUNCTION n(x INT64) AS (COUNT(*)); SELECT n(x) AS n FROM UNNEST([1,2]) x", &serde_json::json!({})).unwrap();
    assert_eq!(r.rows[0]["n"], 2);
    assert!(e.query("p", "CREATE TEMP AGGREGATE FUNCTION n(x INT64) AS (COUNT(*)); SELECT n(x) FROM UNNEST(['invalid']) x WHERE FALSE", &serde_json::json!({})).is_err());
}
