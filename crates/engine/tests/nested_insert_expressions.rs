use bq_engine::Engine;
use serde_json::json;

#[test]
fn nested_insert_evaluates_scalar_subqueries_and_parameters() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.t AS SELECT 1 AS id, [1,2] AS a UNION ALL SELECT 2, [8]",
        &json!({}),
    )
    .unwrap();
    let params = json!({"parameterMode":"POSITIONAL","queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"10"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    let r = e.query("p", "UPDATE d.t AS t SET (INSERT a VALUES (?), ((SELECT MAX(id) FROM d.t)), (t.id)) WHERE t.id = ?", &params).unwrap();
    assert_eq!(r.dml_affected_rows, Some(1));
    assert_eq!(
        e.query("p", "SELECT id,a FROM d.t ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"id":1,"a":[1,2,10,2,1]}), json!({"id":2,"a":[8]})]
    );
}

#[test]
fn nested_insert_select_uses_outer_scope_and_order() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.t AS SELECT 1 id, [1,2] a UNION ALL SELECT 2, [8]",
        &json!({}),
    )
    .unwrap();
    let r=e.query("p", "UPDATE d.t AS t SET (INSERT a (SELECT x+t.id FROM UNNEST([2,1]) x ORDER BY x)) WHERE t.id=1", &json!({})).unwrap();
    assert_eq!(r.dml_affected_rows, Some(1));
    assert_eq!(
        e.query("p", "SELECT id,a FROM d.t ORDER BY id", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"id":1,"a":[1,2,2,3]}), json!({"id":2,"a":[8]})]
    );
}

#[test]
fn nested_insert_error_leaves_all_rows_unchanged() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE d.t AS SELECT 1 id, [1] a UNION ALL SELECT 2, CAST(NULL AS ARRAY<INT64>)",
        &json!({}),
    )
    .unwrap();
    assert!(
        e.query(
            "p",
            "UPDATE d.t SET (INSERT a SELECT 9) WHERE TRUE",
            &json!({})
        )
        .is_err()
    );
    let r = e
        .query(
            "p",
            "SELECT id, a IS NULL AS missing, ARRAY_LENGTH(a) n FROM d.t ORDER BY id",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"id":1,"missing":false,"n":1}),
            json!({"id":2,"missing":true,"n":null})
        ]
    );
}

#[test]
fn nested_insert_does_not_evaluate_for_unmatched_rows() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE d.t AS SELECT 1 id, [1] a", &json!({}))
        .unwrap();
    let r = e
        .query(
            "p",
            "UPDATE d.t SET (INSERT a SELECT CAST('invalid' AS INT64)) WHERE FALSE",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.dml_affected_rows, Some(0));
}
