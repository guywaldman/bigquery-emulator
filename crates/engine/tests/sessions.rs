use bq_engine::Engine;
use serde_json::json;

#[test]
fn sessions_isolate_temporary_tables_by_project_and_session() {
    let engine = Engine::open(None).unwrap();
    engine.create_session("p", "one").unwrap();
    engine.create_session("p", "two").unwrap();
    engine.create_session("other", "one").unwrap();
    let one = json!({"__sessionId":"one"});
    let two = json!({"__sessionId":"two"});
    engine
        .query(
            "p",
            "CREATE TEMPORARY TABLE x(n INT64) AS SELECT 1 AS n",
            &one,
        )
        .unwrap();
    assert_eq!(
        engine.query("p", "SELECT n FROM x", &one).unwrap().rows[0]["n"],
        1
    );
    assert!(engine.query("p", "SELECT n FROM x", &two).is_err());
    assert!(engine.query("other", "SELECT n FROM x", &one).is_err());
    assert!(
        engine
            .query(
                "p",
                "CREATE TEMPORARY TABLE bad(n INT64) AS SELECT 'not an integer'",
                &one
            )
            .is_err()
    );
    assert!(engine.query("p", "SELECT * FROM bad", &one).is_err());
    assert_eq!(
        engine.query("p", "SELECT n FROM x", &one).unwrap().rows[0]["n"],
        1
    );
    engine.delete_session("p", "one").unwrap();
    assert!(engine.query("p", "SELECT 1", &one).is_err());
}
