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
        "SELECT (WITH gr() AS GROUP ROWS SELECT MAX(t.name) FROM gr()) FROM d.t t",
        "SELECT (WITH gr() AS GROUP ROWS SELECT 1) FROM d.t",
        "SELECT ARRAY(WITH gr() AS GROUP ROWS SELECT AS STRUCT * FROM gr()) FROM d.t",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}
