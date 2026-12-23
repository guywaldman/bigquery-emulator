use bq_engine::Engine;
use serde_json::json;

#[test]
fn extrema_handle_many_arguments_null_and_nan() {
    let e = Engine::open(None).unwrap();
    let args = (0..32).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let sql = format!("SELECT LEAST({args}) AS lo,GREATEST({args}) AS hi");
    let translated = googlesql::translate("p", None, &sql).unwrap().0;
    assert!(translated.len() < 32_000);
    let r = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"lo":0,"hi":31})]);
    let r = e.query("p", "SELECT LEAST(a,b) AS n,IS_NAN(LEAST(x,y)) AS nan,IS_NAN(GREATEST(y,x)) AS nan2 FROM (SELECT CAST(NULL AS INT64) a,2 AS b,CAST('NaN' AS FLOAT64) x,1.0 AS y)", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"n":null,"nan":true,"nan2":true})]);
    let r = e.query("p", "SELECT LEAST('b','a') AS s,LEAST(NUMERIC '1.1',NUMERIC '2.2') AS n,LEAST(DATE '2024-01-02',DATE '2024-01-01') AS d", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"s":"a","n":"1.100000000","d":"2024-01-01"})]
    );
    assert_eq!(r.schema["fields"][1]["type"], "NUMERIC");
}
