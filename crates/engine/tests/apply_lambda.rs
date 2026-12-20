use bq_engine::Engine;
use serde_json::json;

#[test]
fn apply_evaluates_input_once() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT APPLY(10, x -> x+1) AS n, APPLY('abc', x -> CONCAT(x, x)) AS s, APPLY(NULL, x -> x IS NULL) AS z, APPLY(RAND(), x -> x=x) AS same";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":11,"s":"abcabc","z":true,"same":true})]
    );
    assert!(
        e.query("p", "SELECT APPLY(SQRT(-1), x -> x+1)", &json!({}))
            .is_err()
    );
}

#[test]
fn chained_apply_and_correlated_capture() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT x, (x).APPLY(v -> y-v) AS difference, (x).APPLY(v -> v+1000).APPLY(v -> CAST(v AS STRING)) AS s FROM (SELECT 1 AS x, 101 AS y)";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"x":1,"difference":100,"s":"1001"})]
    );
}

#[test]
fn safe_apply_handles_body_errors_without_swallowing_input_errors() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT SAFE.APPLY(1, x -> x+1) AS ok, SAFE.APPLY(9223372036854775807, x -> x+1) AS overflow";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"ok":2,"overflow":null})]
    );
    assert!(
        e.query(
            "p",
            "SELECT SAFE.APPLY(ERROR('input'), x -> x+1)",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn chained_apply_handles_parentheses_inside_string() {
    let e = Engine::open(None).unwrap();
    assert_eq!(
        e.query("p", "SELECT ('a)').APPLY(x -> x) AS x", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"x":"a)"})]
    );
}
