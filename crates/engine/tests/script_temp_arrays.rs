use bq_engine::Engine;
use serde_json::json;

#[test]
fn temp_tables_persist_array_values() {
    let e = Engine::open(None).unwrap();
    let sql = "CREATE TEMP TABLE t (a ARRAY<INT64>, s ARRAY<STRUCT<v INT64>>, n ARRAY<STRUCT<v NUMERIC>>); INSERT INTO t SELECT [1,2],[STRUCT(3 AS v)],[STRUCT(NUMERIC '2.5' AS v)]; UPDATE t SET a=ARRAY_CONCAT(a,[4]) WHERE TRUE; SELECT a,s,n FROM t;";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        r.rows,
        vec![json!({"a":[1,2,4],"s":[{"v":3}],"n":[{"v":"2.500000000"}]})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    assert_eq!(r.schema["fields"][0]["mode"], "REPEATED");
    assert_eq!(r.schema["fields"][2]["fields"][0]["type"], "NUMERIC");
}

#[test]
fn temp_struct_field_update_preserves_siblings_and_nulls() {
    let e = Engine::open(None).unwrap();
    let sql = "CREATE TEMP TABLE t AS SELECT STRUCT(10 AS v,30 AS sibling) AS metadata UNION ALL SELECT CAST(NULL AS STRUCT<v INT64,sibling INT64>); UPDATE t SET metadata.v=20 WHERE TRUE; SELECT metadata FROM t ORDER BY metadata.v;";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows.len(), 2);
    assert!(r.rows.contains(&json!({"metadata":{"v":20,"sibling":30}})));
    assert!(r.rows.contains(&json!({"metadata":null})));
    assert!(e.query("p", "CREATE TEMP TABLE t AS SELECT STRUCT(10 AS v) AS metadata; UPDATE t SET metadata.missing=20 WHERE TRUE; SELECT metadata FROM t;", &json!({})).is_err());
}

#[test]
fn temp_ctas_expands_lateral_struct_arrays() {
    let e = Engine::open(None).unwrap();
    let sql = "DECLARE factor INT64 DEFAULT 2; CREATE TEMP TABLE source(id INT64, vals ARRAY<STRUCT<v INT64>>); INSERT INTO source SELECT 1,[STRUCT(10 AS v),STRUCT(20 AS v)] UNION ALL SELECT 2,[STRUCT(30 AS v)]; CREATE TEMP TABLE expanded AS SELECT s.id,e.v*factor AS v FROM source s CROSS JOIN UNNEST(s.vals) e; SELECT id,SUM(v) AS total FROM expanded GROUP BY id ORDER BY id;";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        r.rows,
        vec![json!({"id":1,"total":60}), json!({"id":2,"total":60})]
    );
    assert_eq!(r.schema["fields"][1]["type"], "INTEGER");
}
