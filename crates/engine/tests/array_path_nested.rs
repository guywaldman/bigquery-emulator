use bq_engine::Engine;
use serde_json::json;
#[test]
fn nested_struct_array_paths_preserve_nulls_and_order() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT v FROM UNNEST([STRUCT([STRUCT(STRUCT([STRUCT(5 AS zz)] AS z) AS y)] AS x), STRUCT([STRUCT(CAST(NULL AS STRUCT<z ARRAY<STRUCT<zz INT64>>>))]), STRUCT([STRUCT(STRUCT([STRUCT(6)]))])].x.y.z.zz) v ORDER BY v";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":5}), json!({"v":6})]
    );
    let mismatch = "SELECT FLATTEN([STRUCT([STRUCT(STRUCT([STRUCT(5 AS zz)] AS z) AS y)] AS x), STRUCT([STRUCT(CAST(NULL AS STRUCT<wrong ARRAY<STRUCT<zz INT64>>>))])].x.y.z.zz)";
    assert!(e.query("p", mismatch, &json!({})).is_err());
}
