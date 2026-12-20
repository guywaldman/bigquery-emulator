use bq_engine::Engine;
use serde_json::json;

#[test]
fn narrower_integer_casts_accept_signed_hex_and_check_bounds() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(' +0x121 ' AS INT32) AS a, CAST('-0x100' AS INT32) AS b, CAST('0xFFFFFFFF' AS UINT32) AS c, CAST('0xffffffffffffffff' AS UINT64) AS d, SAFE_CAST('1.5' AS INT32) IS NULL AS invalid, SAFE_CAST('0x100000000' AS UINT32) IS NULL AS overflow, CAST(-1.5 AS INT32) AS rounded";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":289,"b":-256,"c":4294967295u64,"d":18446744073709551615u64,"invalid":true,"overflow":true,"rounded":-2})
        ]
    );
    assert!(
        e.query("p", "SELECT CAST('1e3' AS INT32)", &json!({}))
            .is_err()
    );
}
