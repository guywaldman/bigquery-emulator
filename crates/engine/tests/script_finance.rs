use bq_engine::Engine;
use serde_json::json;

#[test]
fn numeric_updates_and_audit_use_script_variables() {
    let e = Engine::open(None).unwrap();
    let sql = "DECLARE i INT64 DEFAULT 0; CREATE TEMP TABLE balances(id INT64, amount NUMERIC); CREATE TEMP TABLE audit(iteration INT64, amount NUMERIC); INSERT INTO balances SELECT 1, NUMERIC '10'; WHILE i<2 DO UPDATE balances SET amount=amount+NUMERIC '0.1' WHERE id=1; SET i=i+1; INSERT INTO audit SELECT i,(SELECT amount FROM balances WHERE id=1); END WHILE; SELECT amount,(SELECT SUM(amount) FROM audit) AS total FROM balances;";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        r.rows,
        vec![json!({"amount":"10.200000000","total":"20.300000000"})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.schema["fields"][1]["type"], "NUMERIC");
    let sql = "DECLARE i INT64 DEFAULT 0; CREATE TEMP TABLE balances(amount NUMERIC); INSERT INTO balances SELECT NUMERIC '10.000000001'; WHILE i<2 DO UPDATE balances SET amount=amount+NUMERIC '0.000000001' WHERE TRUE; SET i=i+1; END WHILE; SELECT amount FROM balances;";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"amount":"10.000000003"})]);
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
}

#[test]
fn dynamic_date_interval_in_grouped_projection() {
    let e = Engine::open(None).unwrap();
    for interval in ["(MOD(id,100))", "MOD(id,100)", "MOD (id,100)"] {
        let sql = format!(
            "SELECT DATE_ADD(DATE '2024-01-01', INTERVAL {interval} DAY) AS d,COUNT(*) AS n FROM UNNEST([1,1,2]) id GROUP BY d ORDER BY d"
        );
        let r = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(
            r.rows,
            vec![
                json!({"d":"2024-01-02","n":2}),
                json!({"d":"2024-01-03","n":1})
            ]
        );
    }
}

#[test]
fn exception_rollback_restores_updates_and_inserts() {
    let e = Engine::open(None).unwrap();
    let sql = "CREATE TEMP TABLE t AS SELECT 1 id,10 v UNION ALL SELECT 2,20; BEGIN BEGIN TRANSACTION; UPDATE t SET v=v+1; INSERT INTO t VALUES (3,30); SELECT ERROR('fail'); EXCEPTION WHEN ERROR THEN ROLLBACK TRANSACTION; END; SELECT ARRAY_AGG(STRUCT(id,v) ORDER BY id) AS entries FROM t;";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"entries":[{"id":1,"v":10},{"id":2,"v":20}]})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "RECORD");
    assert_eq!(r.schema["fields"][0]["mode"], "REPEATED");
}

#[test]
fn nested_templated_udfs_compose_with_aggregation() {
    let e = Engine::open(None).unwrap();
    let sql = "CREATE TEMP FUNCTION f(x ANY TYPE) AS (STRUCT(x.a*2 AS doubled,x.b AS label)); CREATE TEMP FUNCTION g(x ANY TYPE) AS (f(x).doubled+1); SELECT SUM(g(s)) result FROM UNNEST([STRUCT(1 AS a,'a' AS b),STRUCT(2 AS a,'b' AS b)]) s;";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"result":8})]);
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
}

#[test]
fn struct_inserts_use_ordinal_fields_and_reject_wrong_arity() {
    let e = Engine::open(None).unwrap();
    let sql = "CREATE TEMP TABLE t (id INT64, s STRUCT<a INT64,b INT64>, arr ARRAY<STRUCT<a INT64,b INT64>>); INSERT INTO t (arr,s,id) VALUES ([STRUCT(3 AS b,4 AS a)],STRUCT(10 AS b,20 AS a),1), ([STRUCT(5,6)],STRUCT(30,40),2); SELECT id,s,arr FROM t ORDER BY id;";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"id":1,"s":{"a":10,"b":20},"arr":[{"a":3,"b":4}]}),
            json!({"id":2,"s":{"a":30,"b":40},"arr":[{"a":5,"b":6}]})
        ]
    );
    let sql = "CREATE TEMP TABLE t(s STRUCT<a INT64,b INT64>); INSERT INTO t VALUES (STRUCT(1 AS a,2 AS b)); BEGIN INSERT INTO t VALUES (STRUCT(3 AS a,4 AS b,5 AS c)); EXCEPTION WHEN ERROR THEN SELECT 1; END; SELECT * FROM t;";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"s":{"a":1,"b":2}})]);

    let config = json!({"queryParameters":[
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"7"}},
        {"parameterType":{"type":"INT64"},"parameterValue":{"value":"8"}}
    ]});
    let sql = "CREATE TEMP TABLE t (s STRUCT<a INT64,b STRUCT<x INT64>>); INSERT INTO t VALUES (STRUCT(? AS a,NULL AS b)), (STRUCT(? AS a,STRUCT(9 AS y) AS b)); SELECT * FROM t ORDER BY s.a;";
    let r = e.query("p", sql, &config).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"s":{"a":7,"b":null}}),
            json!({"s":{"a":8,"b":{"x":9}}})
        ]
    );
}

#[test]
fn struct_insert_values_evaluate_once_and_keep_nested_null_fields() {
    let e = Engine::open(None).unwrap();
    let rows = (0..300)
        .map(|_| "(IF(RAND()<0.5,NULL,STRUCT(42 AS a)))")
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "CREATE TEMP TABLE t(s STRUCT<a INT64>); INSERT INTO t VALUES {rows}; SELECT COUNTIF(s IS NOT NULL AND s.a IS NULL) AS invalid FROM t;"
    );
    let r = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"invalid":0})]);
    let sql = "CREATE TEMP TABLE t(s STRUCT<a STRING,b STRING>, arr ARRAY<STRUCT<v INT64>>); INSERT INTO t VALUES (STRUCT(',' AS b,')' AS a),[STRUCT(NULL AS v)]), (STRUCT('(' AS b,']' AS a),[STRUCT(2 AS v)]); SELECT s,arr FROM t ORDER BY s.a;";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"s":{"a":"(","b":"]"},"arr":[{"v":2}]}),
            json!({"s":{"a":",","b":")"},"arr":[{"v":null}]})
        ]
    );
}
