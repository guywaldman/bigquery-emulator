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
