use bq_engine::Engine;
use serde_json::json;

#[test]
fn safe_division_returns_null_for_errors() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT SAFE.DIV(1,0) AS zero, SAFE.DIV(7,2) AS quotient, SAFE.DIV(-9223372036854775808,-1) AS overflow, SAFE.DIV(BIGNUMERIC '1',BIGNUMERIC '0') AS big_zero, SAFE.DIV(BIGNUMERIC '7',BIGNUMERIC '2') AS big_n, SAFE.DIV(NUMERIC '7',NUMERIC '2') AS num_n, SAFE.DIV(NUMERIC '1',NUMERIC '0') AS num_zero", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"zero":null,"quotient":3,"overflow":null,"big_zero":null,"big_n":{"__bq_bignumeric":"3"},"num_n":"3.000000000","num_zero":null})
        ]
    );
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    assert_eq!(r.schema["fields"][3]["type"], "BIGNUMERIC");
    assert_eq!(r.schema["fields"][4]["type"], "BIGNUMERIC");
    assert_eq!(r.schema["fields"][5]["type"], "NUMERIC");
    assert!(e.query("p", "SELECT DIV(1,0)", &json!({})).is_err());
    let r = e
        .query(
            "p",
            "SELECT DIV(NUMERIC '7',NUMERIC '2') AS n, DIV(BIGNUMERIC '7',BIGNUMERIC '2') AS b",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["n"], "3.000000000");
    assert_eq!(r.rows[0]["b"]["__bq_bignumeric"], "3");
    assert_eq!(r.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(r.schema["fields"][1]["type"], "BIGNUMERIC");
}
