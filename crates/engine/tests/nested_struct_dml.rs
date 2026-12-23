use serde_json::json;

#[test]
fn nested_struct_updates_preserve_siblings_and_offset_scope() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE d.t AS SELECT 1 AS id, [STRUCT(10 AS v,[3,4] AS sibling),STRUCT(20 AS v,[5] AS sibling)] AS items UNION ALL SELECT 2,[STRUCT(30 AS v,[6] AS sibling)]", &json!({})).unwrap();
    let sql = "UPDATE d.t SET (UPDATE items WITH OFFSET AS v SET v = -9 WHERE v = 1) WHERE TRUE";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().dml_affected_rows,
        Some(2)
    );
    let rows = e
        .query("p", "SELECT id,items FROM d.t ORDER BY id", &json!({}))
        .unwrap()
        .rows;
    assert_eq!(
        rows,
        vec![
            json!({"id":1,"items":[{"v":10,"sibling":[3,4]},{"v":-9,"sibling":[5]}]}),
            json!({"id":2,"items":[{"v":30,"sibling":[6]}]})
        ]
    );
    e.query(
        "p",
        "UPDATE d.t SET (UPDATE items WITH OFFSET SET v = v + offset WHERE TRUE) WHERE id=1",
        &json!({}),
    )
    .unwrap();
    let rows = e
        .query("p", "SELECT items FROM d.t WHERE id=1", &json!({}))
        .unwrap()
        .rows;
    assert_eq!(
        rows,
        vec![json!({"items":[{"v":10,"sibling":[3,4]},{"v":-8,"sibling":[5]}]})]
    );
}

#[test]
fn nested_assertions_are_per_outer_row_and_atomic() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.t AS SELECT 1 id,[1,2,3] a UNION ALL SELECT 2,[2,4]",
        &json!({}),
    )
    .unwrap();
    let sql = "UPDATE d.t SET (DELETE a WHERE a=2 ASSERT_ROWS_MODIFIED 1) WHERE TRUE";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().dml_affected_rows,
        Some(2)
    );
    assert_eq!(
        e.query("p", "SELECT id,a FROM d.t ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"id":1,"a":[1,3]}), json!({"id":2,"a":[4]})]
    );
    let sql = "UPDATE d.t SET (UPDATE a SET a=a+10 WHERE a=3 ASSERT_ROWS_MODIFIED 1) WHERE TRUE";
    assert!(e.query("p", sql, &json!({})).is_err());
    assert_eq!(
        e.query("p", "SELECT id,a FROM d.t ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"id":1,"a":[1,3]}), json!({"id":2,"a":[4]})]
    );
    let args = json!({"parameterMode":"NAMED","queryParameters":[{"name":"n","parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    e.query(
        "p",
        "UPDATE d.t SET (UPDATE a SET a=a+10 WHERE a=3 ASSERT_ROWS_MODIFIED @n) WHERE id=1",
        &args,
    )
    .unwrap();
    assert_eq!(
        e.query("p", "SELECT a FROM d.t WHERE id=1", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"a":[1,13]})]
    );
}

#[test]
fn whole_record_update_and_merge_assign_by_position() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let q = |s: &str| e.query("p", s, &json!({}));
    q("CREATE TABLE d.t (id INT64, s STRUCT<a INT64,b INT64>)").unwrap();
    q("INSERT INTO d.t VALUES (1, STRUCT(10 AS a,20 AS b))").unwrap();
    q("UPDATE d.t SET s=STRUCT(30 AS b,40 AS a) WHERE id=1").unwrap();
    assert_eq!(
        q("SELECT s.a AS a,s.b AS b FROM d.t").unwrap().rows[0],
        json!({"a":30,"b":40})
    );
    q("UPDATE d.t SET s=src FROM (SELECT STRUCT(50 AS b,60 AS a) AS src) WHERE id=1").unwrap();
    assert_eq!(
        q("SELECT s.a AS a,s.b AS b FROM d.t").unwrap().rows[0],
        json!({"a":50,"b":60})
    );
    for expr in [
        "STRUCT(1 AS x,2 AS y,3 AS z)",
        "STRUCT(1 AS x)",
        "STRUCT('1' AS x,2 AS y)",
    ] {
        assert!(q(&format!("UPDATE d.t SET s={expr} WHERE id=1")).is_err());
    }
    assert_eq!(
        q("SELECT s.a AS a,s.b AS b FROM d.t").unwrap().rows[0],
        json!({"a":50,"b":60})
    );
    q("MERGE d.t AS t USING (SELECT 1 AS id, STRUCT(101 AS b,102 AS a) AS s UNION ALL SELECT 2, STRUCT(201 AS b,202 AS a)) AS src ON t.id=src.id WHEN MATCHED THEN UPDATE SET s=src.s WHEN NOT MATCHED THEN INSERT (id,s) VALUES (src.id,src.s)").unwrap();
    assert_eq!(
        q("SELECT id,s.a AS a,s.b AS b FROM d.t ORDER BY id")
            .unwrap()
            .rows,
        vec![
            json!({"id":1,"a":101,"b":102}),
            json!({"id":2,"a":201,"b":202})
        ]
    );
    assert!(q("MERGE d.t AS t USING (SELECT 1 AS id, STRUCT(1 AS x,2 AS y,3 AS z) AS s UNION ALL SELECT 3, STRUCT(4 AS x,5 AS y,6 AS z)) AS src ON t.id=src.id WHEN MATCHED THEN UPDATE SET s=src.s WHEN NOT MATCHED THEN INSERT (id,s) VALUES (src.id,src.s)").is_err());
    assert_eq!(q("SELECT COUNT(*) AS n FROM d.t").unwrap().rows[0]["n"], 2);
    q("MERGE d.t AS t USING (SELECT 1 AS id, STRUCT(301 AS b,302 AS a) AS s UNION ALL SELECT 3, STRUCT(401 AS b,402 AS a)) AS src ON t.id=src.id WHEN NOT MATCHED THEN INSERT (id,s) VALUES (src.id,src.s) WHEN MATCHED THEN UPDATE SET s=src.s").unwrap();
    assert_eq!(
        q("SELECT id,s.a AS a,s.b AS b FROM d.t WHERE id IN (1,3) ORDER BY id")
            .unwrap()
            .rows,
        vec![
            json!({"id":1,"a":301,"b":302}),
            json!({"id":3,"a":401,"b":402})
        ]
    );
    q("MERGE d.t AS t USING (SELECT 4 AS id) AS src ON t.id=src.id WHEN NOT MATCHED THEN INSERT (id,s) VALUES (src.id, STRUCT<b INT64,a INT64>(501,502))").unwrap();
    assert_eq!(
        q("SELECT s.a AS a,s.b AS b FROM d.t WHERE id=4")
            .unwrap()
            .rows[0],
        json!({"a":501,"b":502})
    );
}

#[test]
fn temporary_record_update_is_positional() {
    let e = bq_engine::Engine::open(None).unwrap();
    let sql = "CREATE TEMP TABLE t (s STRUCT<a INT64,b INT64>); INSERT INTO t VALUES (STRUCT(1 AS a,2 AS b)); UPDATE t SET s=STRUCT(3 AS b,4 AS a) WHERE TRUE; SELECT s.a AS a,s.b AS b FROM t;";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows[0],
        json!({"a":3,"b":4})
    );
}

#[test]
fn whole_record_default_is_accepted_in_update_and_merge() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let q = |sql: &str| e.query("p", sql, &json!({}));
    q("CREATE TABLE d.t (id INT64, s STRUCT<a INT64,b INT64>, other STRUCT<a INT64,b INT64>)")
        .unwrap();
    q("INSERT INTO d.t (id,s) VALUES (1, STRUCT(1 AS a,2 AS b))").unwrap();
    q("UPDATE d.t SET s=DEFAULT, other=STRUCT(3 AS b,4 AS a) WHERE id=1").unwrap();
    assert_eq!(
        q("SELECT s IS NULL AS empty FROM d.t").unwrap().rows[0]["empty"],
        true
    );
    assert_eq!(
        q("SELECT other.a AS a, other.b AS b FROM d.t")
            .unwrap()
            .rows[0],
        json!({"a":3,"b":4})
    );
    q("MERGE d.t AS t USING (SELECT 1 AS id UNION ALL SELECT 2) AS src ON t.id=src.id WHEN MATCHED THEN UPDATE SET s=DEFAULT WHEN NOT MATCHED THEN INSERT (id,s) VALUES (src.id,DEFAULT)").unwrap();
    assert_eq!(
        q("SELECT id,s IS NULL AS empty FROM d.t ORDER BY id")
            .unwrap()
            .rows,
        vec![json!({"id":1,"empty":true}), json!({"id":2,"empty":true})]
    );
    q("INSERT INTO d.t (id,s) VALUES (3, DEFAULT), (4, STRUCT(7 AS b,8 AS a))").unwrap();
    assert_eq!(
        q("SELECT s IS NULL AS empty FROM d.t WHERE id=3")
            .unwrap()
            .rows[0]["empty"],
        true
    );
    assert_eq!(
        q("SELECT s.a AS a,s.b AS b FROM d.t WHERE id=4")
            .unwrap()
            .rows[0],
        json!({"a":7,"b":8})
    );
}
