use bq_engine::Engine;
use serde_json::json;

#[test]
fn safe_error_evaluates_argument_and_returns_null() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT SAFE.ERROR('message') AS a, CAST(SAFE.ERROR('message') AS BYTES) AS b, IF(FALSE, SAFE.ERROR('ignored'), 7) AS c", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":null,"b":null,"c":7})]);
    assert!(
        e.query("p", "SELECT SAFE.ERROR(IF(1/0 = 0, 'x', 'y'))", &json!({}))
            .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT SAFE.ERROR(ERROR('argument error'))",
            &json!({})
        )
        .is_err()
    );
    assert!(e.query("p", "SELECT SAFE.ERROR(42)", &json!({})).is_err());
}
