use bq_engine::Engine;
use serde_json::json;

#[test]
fn lax_string_canonicalizes_json_numbers() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT LAX_STRING(JSON '10.0') AS a, LAX_STRING(JSON '-0.0') AS b, LAX_STRING(JSON '1.1e2') AS c, LAX_STRING(JSON '1e100') AS d, LAX_STRING(JSON '\"1.1e2\"') AS s, LAX_STRING(JSON '18446744073709551615') AS i, LAX_STRING(JSON 'null') AS n";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":"10","b":"0","c":"110","d":"1e+100","s":"1.1e2","i":"18446744073709551615","n":null})
        ]
    );
    let r = e
        .query(
            "p",
            "SELECT LAX_STRING(JSON '-3.40282e+38') AS a, LAX_STRING(JSON '2.22507e-308') AS b",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"a":"-3.40282e+38","b":"2.22507e-308"})]);
    let r = e.query("p", "SELECT TYPEOF(LAX_STRING(JSON '10.0')) AS t, TO_JSON(CAST('NaN' AS FLOAT64)) AS n, TO_JSON(b'abc') AS b", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"t":"STRING","n":"\"NaN\"","b":"\"YWJj\""})]
    );
    let r = e
        .query(
            "p",
            "SELECT LAX_STRING(PARSE_JSON('  10.0  ')) AS a",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"a":"10"})]);
}
