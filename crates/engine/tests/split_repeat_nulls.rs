use serde_json::json;
#[test]
fn split_and_repeat_preserve_null_types_and_values() {
    let e = bq_engine::Engine::open(None).unwrap();
    let q = "SELECT SPLIT(NULL) a,SPLIT(NULL,',') b,SPLIT('x',NULL) c,SPLIT(NULL,NULL) d,REPEAT(NULL,10) e,REPEAT('ab',NULL) f,REPEAT(NULL,NULL) g";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":null,"b":null,"c":null,"d":null,"e":null,"f":null,"g":null})]
    );

    assert!(
        result.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "STRING")
    );
    for q in [
        "SELECT REPEAT('abc',-1)",
        "SELECT REPEAT('é',5242881)",
        "SELECT REPEAT(b'\\xff',10485761)",
        "SELECT REPEAT('a',9223372036854775807)",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
    assert_eq!(
        e.query("p", "SELECT LENGTH(REPEAT('é',5242880)) AS n", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":5242880})]
    );
    assert_eq!(
        e.query("p", "SELECT LENGTH(REPEAT('é',524288)) AS n", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"n":524288})]
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT REPEAT(NULL,-1) AS a, REPEAT('',9223372036854775807) AS b",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"a":null,"b":""})]
    );
    assert_eq!(
        e.query(
            "p",
            "SELECT REPEAT('é',2) AS a, TO_HEX(REPEAT(b'\\xff',2)) AS b",
            &json!({})
        )
        .unwrap()
        .rows,
        vec![json!({"a":"éé","b":"ffff"})]
    );
}
