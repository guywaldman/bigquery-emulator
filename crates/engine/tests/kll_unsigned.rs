use bq_engine::Engine;
use serde_json::json;

#[test]
fn unsigned_sketches_preserve_full_range_and_type() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "WITH s AS (SELECT KLL_QUANTILES.INIT_UINT64(x) sketch FROM UNNEST(ARRAY<UINT64>[0, 1, 9223372036854775808, 18446744073709551615]) x) SELECT KLL_QUANTILES.EXTRACT_UINT64(sketch, 3) AS q, KLL_QUANTILES.EXTRACT_POINT_UINT64(sketch, 1.0) AS max, KLL_QUANTILES.EXTRACT_RELATIVE_RANK_UINT64(sketch, value => CAST(1 AS UINT64)) AS rank FROM s", &json!({})).unwrap();
    assert_eq!(
        r.rows[0]["q"],
        json!([
            0_u64,
            1_u64,
            9223372036854775808_u64,
            18446744073709551615_u64
        ])
    );
    assert_eq!(r.rows[0]["max"], json!(18446744073709551615_u64));
    assert_eq!(r.rows[0]["rank"], json!(0.25));
    let merged = e.query("p", "WITH chunks AS (SELECT KLL_QUANTILES.INIT_UINT64(x) sketch FROM UNNEST(ARRAY<UINT64>[0, 9223372036854775808]) x UNION ALL SELECT KLL_QUANTILES.INIT_UINT64(x) sketch FROM UNNEST(ARRAY<UINT64>[1, 18446744073709551615]) x) SELECT KLL_QUANTILES.MERGE_UINT64(sketch, 3) AS q FROM chunks", &json!({})).unwrap();
    assert_eq!(
        merged.rows[0]["q"],
        json!([
            0_u64,
            1_u64,
            9223372036854775808_u64,
            18446744073709551615_u64
        ])
    );
    assert!(e.query("p", "SELECT KLL_QUANTILES.EXTRACT_INT64(KLL_QUANTILES.INIT_UINT64(x), 2) FROM UNNEST(ARRAY<UINT64>[1,2]) x", &json!({})).is_err());
}
