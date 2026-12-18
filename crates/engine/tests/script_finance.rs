use bq_engine::Engine;
use serde_json::json;

#[test]
fn numeric_updates_and_audit_use_script_variables() {
    let e = Engine::open(None).unwrap();
    let sql = "DECLARE i INT64 DEFAULT 0; CREATE TEMP TABLE balances(id INT64, amount NUMERIC); CREATE TEMP TABLE audit(iteration INT64, amount NUMERIC); INSERT INTO balances SELECT 1, NUMERIC '10'; WHILE i<2 DO UPDATE balances SET amount=amount+NUMERIC '0.1' WHERE id=1; SET i=i+1; INSERT INTO audit SELECT i,(SELECT amount FROM balances WHERE id=1); END WHILE; SELECT amount,(SELECT SUM(amount) FROM audit) AS total FROM balances;";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        r.rows,
        vec![json!({"amount":"10.200000000","total":"20.300000000"})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.schema["fields"][1]["type"], "NUMERIC");
    let sql = "DECLARE i INT64 DEFAULT 0; CREATE TEMP TABLE balances(amount NUMERIC); INSERT INTO balances SELECT NUMERIC '10.000000001'; WHILE i<2 DO UPDATE balances SET amount=amount+NUMERIC '0.000000001' WHERE TRUE; SET i=i+1; END WHILE; SELECT amount FROM balances;";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"amount":"10.000000003"})]);
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
}

#[test]
fn dynamic_date_interval_in_grouped_projection() {
    let e = Engine::open(None).unwrap();
    for interval in ["(MOD(id,100))", "MOD(id,100)", "MOD (id,100)"] {
        let sql = format!(
            "SELECT DATE_ADD(DATE '2024-01-01', INTERVAL {interval} DAY) AS d,COUNT(*) AS n FROM UNNEST([1,1,2]) id GROUP BY d ORDER BY d"
        );
        let r = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(
            r.rows,
            vec![
                json!({"d":"2024-01-02","n":2}),
                json!({"d":"2024-01-03","n":1})
            ]
        );
    }
}
