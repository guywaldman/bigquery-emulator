use bq_engine::Engine;
use serde_json::json;

#[test]
fn returning_rows_and_counts_follow_mutations() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` (id INT64, v STRING)", &json!({}))
        .unwrap();
    let r = e
        .query(
            "p",
            "INSERT INTO `p.d.t` VALUES (1, 'a'), (2, 'b') THEN RETURN id, v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.dml_affected_rows, Some(2));
    assert_eq!(
        r.rows,
        vec![json!({"id":1,"v":"a"}), json!({"id":2,"v":"b"})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    let r = e
        .query(
            "p",
            "UPDATE `p.d.t` SET v = 'c' WHERE id = 1 THEN RETURN id, v",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.dml_affected_rows, Some(1));
    assert_eq!(r.rows, vec![json!({"id":1,"v":"c"})]);
    let r = e
        .query(
            "p",
            "DELETE FROM `p.d.t` WHERE id = 2 THEN RETURN *",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.dml_affected_rows, Some(1));
    assert_eq!(r.rows, vec![json!({"id":2,"v":"b"})]);
    let r = e
        .query(
            "p",
            "UPDATE `p.d.t` SET v = 'x' WHERE FALSE THEN RETURN id",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.dml_affected_rows, Some(0));
    assert!(r.rows.is_empty());
    let r = e
        .query(
            "p",
            "UPDATE `p.d.t` SET v = 'd' WHERE id = 1 THEN RETURN WITH ACTION *",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.dml_affected_rows, Some(1));
    assert_eq!(r.rows, vec![json!({"id":1,"v":"d","ACTION":"UPDATE"})]);
    assert_eq!(r.schema["fields"][2]["name"], "ACTION");
    let r = e
        .query(
            "p",
            "DELETE FROM `p.d.t` WHERE id = 1 THEN RETURN WITH ACTION *",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"id":1,"v":"d","ACTION":"DELETE"})]);
    let r = e
        .query(
            "p",
            "INSERT INTO `p.d.t` VALUES (3, 'e') THEN RETURN WITH ACTION *",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"id":3,"v":"e","ACTION":"INSERT"})]);
}

#[test]
fn returning_failure_rolls_back_and_action_conflicts_do_not_mutate() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.t` (id INT64, action STRING)",
        &json!({}),
    )
    .unwrap();
    e.query("p", "INSERT INTO `p.d.t` VALUES (1, 'before')", &json!({}))
        .unwrap();
    assert!(
        e.query(
            "p",
            "UPDATE `p.d.t` SET id = 2 WHERE TRUE THEN RETURN WITH ACTION *",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.stream(
            "p",
            "UPDATE `p.d.t` SET id = 3 WHERE TRUE THEN RETURN id",
            &json!({}),
            |_| Err(bq_engine::Error::Invalid("consumer failed".into()))
        )
        .is_err()
    );
    let r = e
        .query("p", "SELECT id, action FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(r.rows, vec![json!({"id":1,"action":"before"})]);
}

#[test]
fn returning_uses_the_existing_session() {
    let e = Engine::open(None).unwrap();
    e.create_session("p", "one").unwrap();
    let config = json!({"__sessionId":"one"});
    e.query(
        "p",
        "CREATE TEMPORARY TABLE t (id INT64) AS SELECT 1 AS id",
        &config,
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "UPDATE t SET id = 2 WHERE TRUE THEN RETURN id",
            &config,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"id":2})]);
    assert_eq!(
        e.query("p", "SELECT id FROM t", &config).unwrap().rows,
        r.rows
    );
}
