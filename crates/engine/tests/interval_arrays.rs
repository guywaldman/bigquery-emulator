use bq_engine::Engine;
use serde_json::json;

#[test]
fn typed_interval_arrays_and_struct_fields() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(NULL AS ARRAY<INTERVAL>) IS NULL AS n, (STRUCT(INTERVAL 2 DAY AS i)).i AS d, (CAST(STRUCT(INTERVAL 2 DAY AS x) AS STRUCT<i INTERVAL>)).i AS c";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":true,"d":"0-0 2 0:0:0","c":"0-0 2 0:0:0"})]
    );
}
