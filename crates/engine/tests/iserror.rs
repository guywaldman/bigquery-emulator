use bq_engine::Engine;
use serde_json::json;

#[test]
fn error_checks_distinguish_sql_null_and_failures() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ISERROR(NULL) a, ISERROR(42) b, ISERROR(1/0) c, ISERROR(CAST('invalid' AS INT64)) d, ISERROR(ISERROR(1/0)) e, IFERROR(CAST(NULL AS INT64),42) f, IFERROR(1/0,42) g, NULLIFERROR(1/0) h";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":false,"b":false,"c":true,"d":true,"e":false,"f":null,"g":42.0,"h":null})]
    );
}
