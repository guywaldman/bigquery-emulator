use bq_engine::Engine;
use serde_json::json;

#[test]
fn bit_casts_use_little_endian_and_validate_width() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", r"SELECT TO_HEX(BIT_CAST_TO_BYTES(CAST(-1 AS INT32))) AS i, TO_HEX(BIT_CAST_TO_BYTES(CAST(-0.0 AS FLOAT))) AS f, BIT_CAST_TO_DOUBLE(b'\x00\x00\x00\x00\x00\x00\xf0\x3f') AS d, BIT_CAST_TO_UINT32(b'\xff\xff\xff\xff') AS u, BIT_CAST_TO_INT64(CAST(18446744073709551615 AS UINT64)) AS signed, BIT_CAST_TO_INT64(-9) AS identity, SAFE.BIT_CAST_TO_FLOAT(b'bad') AS n", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"i":"ffffffff","f":"00000080","d":1.0,"u":4294967295_u64,"signed":-1,"identity":-9,"n":null})
        ]
    );
    assert!(
        e.query("p", "SELECT BIT_CAST_TO_DOUBLE(b'bad')", &json!({}))
            .is_err()
    );
}
