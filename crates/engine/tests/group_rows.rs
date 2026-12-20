use bq_engine::Engine;
use serde_json::json;

fn engine() -> Engine {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p", "CREATE TABLE d.t AS SELECT 1 id, 'A' team, 'anya' name UNION ALL SELECT 2, 'A', 'boren' UNION ALL SELECT 3, 'B', 'carot'", &json!({})).unwrap();
    e
}

#[test]
fn grouped_input_is_available_to_the_subquery() {
    let e = engine();
    let r = e.query("p", "SELECT team, (WITH gr() AS GROUP ROWS SELECT MAX(name) FROM gr()) AS v FROM d.t GROUP BY team ORDER BY team", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"team":"A","v":"boren"}),
            json!({"team":"B","v":"carot"})
        ]
    );
    let r = e.query("p", "SELECT (WITH gr() AS GROUP ROWS SELECT COUNT(*) FROM gr() WHERE id > 1) AS v FROM d.t WHERE false", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":0})]);
    let r = e.query("p", "SELECT team, (WITH gr() AS GROUP ROWS SELECT SUM(g.id) FROM gr() g WHERE g.id > 1) AS v FROM d.t GROUP BY team ORDER BY team", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"team":"A","v":2}), json!({"team":"B","v":3})]
    );
    assert!(
        e.query(
            "p",
            "SELECT (WITH gr() AS GROUP ROWS SELECT id FROM gr()) FROM d.t",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn rejects_unresolved_input_scopes() {
    let e = engine();
    for q in [
        "SELECT (WITH gr() AS GROUP ROWS SELECT MAX(name) FROM gr()) FROM d.t a JOIN d.t b ON a.id=b.id",
        "SELECT (WITH gr() AS GROUP ROWS SELECT 1) FROM d.t",
        "SELECT (WITH gr() AS GROUP ROWS SELECT MAX(t.name) FROM gr() g, d.t t) FROM d.t t",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}

#[test]
fn group_rows_over_cte() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS id, 'a' AS k UNION ALL SELECT 2, 'a' UNION ALL SELECT 3, 'b') SELECT k, (WITH gr() AS GROUP ROWS SELECT SUM(id) FROM gr()) AS total FROM t GROUP BY k ORDER BY k";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"k":"a","total":3}), json!({"k":"b","total":3})]
    );
}

#[test]
fn group_rows_over_derived_table() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT k, (WITH gr() AS GROUP ROWS SELECT SUM(id) FROM gr()) AS total FROM (SELECT 1 AS id, 'a' AS k UNION ALL SELECT 2, 'a' UNION ALL SELECT 3, 'b') AS t GROUP BY k ORDER BY k";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"k":"a","total":3}), json!({"k":"b","total":3})]
    );
}

#[test]
fn group_rows_struct_projection_preserves_fields() {
    let e = engine();
    let sql = "SELECT team, ARRAY(WITH gr() AS GROUP ROWS SELECT AS STRUCT id, name FROM gr() ORDER BY id) AS members FROM d.t GROUP BY team ORDER BY team";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"team":"A","members":[{"id":1,"name":"anya"},{"id":2,"name":"boren"}]}),
            json!({"team":"B","members":[{"id":3,"name":"carot"}]})
        ]
    );
}

#[test]
fn group_rows_struct_star_preserves_column_order() {
    let e = engine();
    let sql = "SELECT ARRAY(WITH gr() AS GROUP ROWS SELECT AS STRUCT * FROM gr() ORDER BY id) AS members FROM d.t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0]["members"],
        json!([{"id":1,"team":"A","name":"anya"},{"id":2,"team":"A","name":"boren"},{"id":3,"team":"B","name":"carot"}])
    );
    assert_eq!(
        result.schema["fields"][0]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["id", "team", "name"]
    );
}

#[test]
fn multiple_group_rows_subqueries_share_input_groups() {
    let e = engine();
    let sql = "SELECT team, (WITH gr() AS GROUP ROWS SELECT COUNT(*) FROM gr()) + (WITH gr() AS GROUP ROWS SELECT SUM(id) FROM gr()) AS n FROM d.t GROUP BY team ORDER BY team";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"team":"A","n":5}), json!({"team":"B","n":4})]
    );
}

#[test]
fn group_rows_inside_cte() {
    let e = engine();
    let sql = "WITH grouped AS (SELECT team, (WITH gr() AS GROUP ROWS SELECT SUM(id) FROM gr()) AS total FROM d.t GROUP BY team) SELECT team, total FROM grouped ORDER BY team";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"team":"A","total":3}), json!({"team":"B","total":3})]
    );
}

#[test]
fn group_rows_resolves_original_relation_qualifier() {
    let e = engine();
    let sql = "SELECT t.team, ARRAY(WITH gr() AS GROUP ROWS SELECT t.name FROM gr() ORDER BY t.id) AS names FROM d.t t GROUP BY t.team ORDER BY t.team";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"team":"A","names":["anya","boren"]}),
            json!({"team":"B","names":["carot"]})
        ]
    );
}

#[test]
fn group_rows_struct_projection_uses_input_qualifier() {
    let e = engine();
    let sql = "SELECT t.team, ARRAY(WITH gr() AS GROUP ROWS SELECT AS STRUCT t.id AS id, t.name AS name FROM gr() ORDER BY t.id) AS members FROM d.t t GROUP BY t.team ORDER BY t.team";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"team":"A","members":[{"id":1,"name":"anya"},{"id":2,"name":"boren"}]}),
            json!({"team":"B","members":[{"id":3,"name":"carot"}]})
        ]
    );
}

#[test]
fn group_rows_qualified_reference_with_inner_alias() {
    let e = engine();
    let sql = "SELECT ARRAY(WITH gr() AS GROUP ROWS SELECT AS STRUCT t.id AS source_id, g.id AS group_id FROM gr() AS g ORDER BY t.id) AS items FROM d.t AS t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows[0]["items"],
        json!([{"source_id":1,"group_id":1},{"source_id":2,"group_id":2},{"source_id":3,"group_id":3}])
    );
}

#[test]
fn group_rows_over_scalar_unnest() {
    let e = Engine::open(None).unwrap();
    for (values, expected) in [
        ("[1,2,CAST(NULL AS INT64)]", json!(null)),
        ("[1,2,5]", json!(true)),
        ("CAST([] AS ARRAY<INT64>)", json!(false)),
    ] {
        let sql = format!(
            "SELECT 5 IN (WITH gr() AS GROUP ROWS SELECT val FROM gr()) AS found FROM UNNEST({values}) AS val"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows, vec![json!({"found":expected})]);
    }
}

#[test]
fn group_rows_inside_conditional_expression() {
    let e = engine();
    let sql = "SELECT id, IF(id > 1, (WITH gr() AS GROUP ROWS SELECT MAX(name) FROM gr()), 'skipped') AS value FROM d.t GROUP BY id ORDER BY id";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"id":1,"value":"skipped"}),
            json!({"id":2,"value":"boren"}),
            json!({"id":3,"value":"carot"})
        ]
    );
}

#[test]
fn nested_subquery_can_read_group_rows() {
    let e = engine();
    let sql = "SELECT team, (WITH gr() AS GROUP ROWS SELECT n FROM (SELECT MAX(name) AS n FROM gr())) AS n FROM d.t GROUP BY team ORDER BY team";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"team":"A","n":"boren"}),
            json!({"team":"B","n":"carot"})
        ]
    );
}

#[test]
fn group_rows_cte_is_visible_to_later_cte() {
    let e = engine();
    let sql = "SELECT ARRAY(WITH gr() AS GROUP ROWS, c AS (SELECT id FROM gr()) SELECT id FROM c ORDER BY id) AS ids FROM d.t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"ids":[1,2,3]})]);
}

#[test]
fn group_rows_qualified_reference_in_later_cte() {
    let e = engine();
    let sql = "SELECT ARRAY(WITH gr() AS GROUP ROWS, c AS (SELECT t.id FROM gr()) SELECT id FROM c ORDER BY id) AS ids FROM d.t AS t";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"ids":[1,2,3]})]);
}
