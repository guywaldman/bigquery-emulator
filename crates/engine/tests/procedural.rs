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
