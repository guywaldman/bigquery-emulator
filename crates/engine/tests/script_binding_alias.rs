use bq_engine::Engine;
use serde_json::json;

#[test]
fn script_variables_do_not_replace_aliases() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "DECLARE iterations INT64 DEFAULT 2; SELECT STRUCT(iterations AS iterations) AS result;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"result":{"iterations":2}})]);
    assert_eq!(r.schema["fields"][0]["fields"][0]["name"], "iterations");
    let r = e.query("p", "DECLARE recovered INT64 DEFAULT 1; BEGIN SELECT ERROR('x'); EXCEPTION WHEN ERROR THEN SET recovered=42; END; SELECT recovered AS recovered;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"recovered":42})]);
    let r = e
        .query(
            "p",
            "DECLARE d DATE DEFAULT DATE '2024-02-17'; SELECT EXTRACT(DAY FROM d) AS v;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":17})]);
    let r = e
        .query(
            "p",
            "DECLARE x INT64 DEFAULT 99; SELECT x AS v FROM (SELECT 7 AS x);",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":7})]);
    let r = e.query("p", "DECLARE x INT64 DEFAULT 99; SELECT (SELECT x FROM (SELECT 7 AS x)) AS inner_value, x AS outer_value;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"inner_value":7,"outer_value":99})]);
    let r = e.query("p", "DECLARE x INT64 DEFAULT 99; SELECT (SELECT x FROM UNNEST([7]) x) AS inner_value, x AS outer_value;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"inner_value":7,"outer_value":99})]);
    let r = e
        .query(
            "p",
            "DECLARE x INT64 DEFAULT 8; SELECT x AS v FROM UNNEST([x]) x;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":8})]);
    let r = e
        .query(
            "p",
            "DECLARE x INT64 DEFAULT 99; WITH t AS (SELECT 7 AS x) SELECT x AS v FROM t;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":7})]);
    let r = e
        .query("p", "DECLARE x INT64 DEFAULT 99; SELECT x x;", &json!({}))
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":99})]);
    let r = e.query("p", "DECLARE x INT64 DEFAULT 99; CREATE TEMP TABLE t (x INT64); INSERT INTO t VALUES(7); SELECT x AS unqualified, t.x AS qualified FROM t;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"unqualified":7,"qualified":7})]);
    let r = e.query("p", "DECLARE x INT64 DEFAULT 99; CREATE TEMP TABLE t (x INT64); INSERT INTO t VALUES(7); SELECT (SELECT x FROM t) AS inner_value, x AS outer_value;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"inner_value":7,"outer_value":99})]);
    let r = e.query("p", "DECLARE x INT64 DEFAULT 99; CREATE TEMP TABLE t (x INT64); INSERT INTO t(x) VALUES(7); UPDATE t SET x=x+1 WHERE x=7; SELECT t.x AS v FROM t;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":8})]);
    let r = e
        .query(
            "p",
            "DECLARE n INT64 DEFAULT 1; SELECT x FROM UNNEST([1,2]) x ORDER BY x LIMIT n;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":1})]);
    let r = e.query("p", "DECLARE x INT64 DEFAULT 99; CREATE TEMP TABLE t (x INT64); INSERT INTO t VALUES(7),(8); DELETE FROM t WHERE x=7; SELECT t.x AS v FROM t;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":8})]);
    let r = e.query("p", "DECLARE t INT64 DEFAULT 99; CREATE TEMP TABLE t(x INT64); INSERT INTO t VALUES(7); SELECT t.x AS v FROM t;", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":7})]);
    let r = e
        .query(
            "p",
            "DECLARE s STRUCT<a INT64> DEFAULT STRUCT(42 AS a); SELECT s.a AS v;",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":42})]);
}
