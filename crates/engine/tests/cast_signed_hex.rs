use bq_engine::Engine;
use serde_json::json;

#[test]
fn cast_signed_hex_strings() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT CAST('-0x100' AS INT64) AS a, CAST(' +0Xff ' AS INT64) AS b, CAST('-0x8000000000000000' AS INT64) AS c, SAFE_CAST('0x8000000000000000' AS INT64) AS d", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":-256,"b":255,"c":i64::MIN,"d":null})]
    );
    assert!(
        e.query(
            "p",
            "SELECT CAST('-0x8000000000000001' AS INT64)",
            &json!({})
        )
        .is_err()
    );
}
