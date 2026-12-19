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
