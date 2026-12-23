use bq_engine::Engine;
use serde_json::json;

#[test]
fn bytes_literals_and_utf8_casts() {
    let e = Engine::open(None).unwrap();
    let q = r#"SELECT TO_HEX(b'\1234') AS a, TO_HEX(b'\X41B') AS b, TO_HEX(b'€') AS c, TO_HEX(rb'\x41') AS d, CAST(b'\xe2\x82\xac' AS STRING) AS s, SAFE_CAST(b'\xff' AS STRING) AS n, CAST(123 AS STRING) AS i"#;
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":"5334","b":"4142","c":"e282ac","d":"5c783431","s":"€","n":null,"i":"123"})]
    );
    assert!(
        e.query("p", r"SELECT CAST(b'\xff' AS STRING)", &json!({}))
            .is_err()
    );
    assert!(e.query("p", r"SELECT b'\u0041'", &json!({})).is_err());
    assert_eq!(
        e.query("p", r"SELECT TO_HEX(b'\377') AS b, '\377' AS s", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"b":"ff","s":"ÿ"})]
    );
    assert!(e.query("p", r"SELECT b'\400'", &json!({})).is_err());
    assert!(e.query("p", r"SELECT '\400'", &json!({})).is_err());
    assert_eq!(e.query("p", "SELECT CAST('abc' AS STRING) AS a, SAFE_CAST('abc' AS STRING) AS b, CAST(NULL AS STRING) IS NULL AS n", &json!({})).unwrap().rows, vec![json!({"a":"abc","b":"abc","n":true})]);
    assert_eq!(
        e.query(
            "p",
            "SELECT b'Ab' = b'ab' AS a, b'abc' = b'abc' AS b, b'abc' < b'abd' AS c",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"a":false,"b":true,"c":true})]
    );
    let q = r"SELECT TO_HEX(LOWER(b'Ab\xff')) AS a, TO_HEX(UPPER(b'aB\xff')) AS b, LOWER('É') AS s, UPPER('é') AS t, LOWER(CAST(NULL AS BYTES)) IS NULL AS n";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":"6162ff","b":"4142ff","s":"é","t":"É","n":true})]
    );
    let r = e
        .query("p", "SELECT SPLIT(b'', b'') AS v", &json!({}))
        .unwrap();
    assert_eq!(r.rows, vec![json!({"v":[""]})]);
}
