use bq_engine::Engine;
use serde_json::json;

#[test]
fn assertions_commit_only_when_row_count_matches() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE `p.d.t` (id INT64)", &json!({}))
        .unwrap();
    let result = e
        .query(
            "p",
            "INSERT INTO `p.d.t` VALUES (1), (2) ASSERT_ROWS_MODIFIED 2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.dml_affected_rows, Some(2));
    let error = e
        .query(
            "p",
            "UPDATE `p.d.t` SET id = 9 WHERE TRUE ASSERT_ROWS_MODIFIED 1",
            &json!({}),
        )
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "ASSERT_ROWS_MODIFIED expected 1 rows modified, but found 2"
    );
    let rows = e
        .query("p", "SELECT id FROM `p.d.t` ORDER BY id", &json!({}))
        .unwrap();
    assert_eq!(rows.rows, vec![json!({"id":1}), json!({"id":2})]);
    let config = json!({"parameterMode":"NAMED", "queryParameters":[{"name":"n", "parameterType":{"type":"INT64"}, "parameterValue":{"value":"1"}}]});
    assert_eq!(
        e.query(
            "p",
            "DELETE FROM `p.d.t` WHERE id = 1 ASSERT_ROWS_MODIFIED @n",
            &config
        )
        .unwrap()
        .dml_affected_rows,
        Some(1)
    );
    assert!(
        e.query(
            "p",
            "DELETE FROM `p.d.t` WHERE TRUE ASSERT_ROWS_MODIFIED NULL",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT id FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"id":2})]
    );
    let returned = e
        .query(
            "p",
            "UPDATE `p.d.t` SET id = 3 WHERE TRUE ASSERT_ROWS_MODIFIED 1 THEN RETURN id",
            &json!({}),
        )
        .unwrap();
    assert_eq!(returned.dml_affected_rows, Some(1));
    assert_eq!(returned.rows, vec![json!({"id":3})]);
    assert!(
        e.query(
            "p",
            "DELETE FROM `p.d.t` WHERE TRUE ASSERT_ROWS_MODIFIED 0 THEN RETURN id",
            &json!({})
        )
        .is_err()
    );
    assert_eq!(
        e.query("p", "SELECT id FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"id":3})]
    );
    let positional = json!({"parameterMode":"POSITIONAL", "queryParameters":[
        {"parameterType":{"type":"INT64"}, "parameterValue":{"value":"3"}},
        {"parameterType":{"type":"INT64"}, "parameterValue":{"value":"1"}}
    ]});
    assert_eq!(
        e.query(
            "p",
            "DELETE FROM `p.d.t` WHERE id = ? ASSERT_ROWS_MODIFIED ?",
            &positional
        )
        .unwrap()
        .dml_affected_rows,
        Some(1)
    );
    let wrong_type = json!({"queryParameters":[{"name":"n", "parameterType":{"type":"STRING"}, "parameterValue":{"value":"0"}}]});
    assert!(
        e.query(
            "p",
            "DELETE FROM `p.d.t` WHERE TRUE ASSERT_ROWS_MODIFIED @n",
            &wrong_type
        )
        .is_err()
    );
    assert_eq!(
        e.query(
            "p",
            "DELETE FROM `p.d.t` WHERE TRUE ASSERT_ROWS_MODIFIED CAST(@n AS INT64)",
            &wrong_type
        )
        .unwrap()
        .dml_affected_rows,
        Some(0)
    );
}
