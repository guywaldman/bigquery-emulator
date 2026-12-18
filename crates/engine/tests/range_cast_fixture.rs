use bq_engine::Engine;
use serde_json::json;
#[test]
fn typed_null_range_casts() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(NULL AS RANGE<DATE>) AS d, CAST(NULL AS RANGE<TIMESTAMP>) AS t, CAST(NULL AS RANGE<DATETIME>) AS dt";
    let r = e
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r.rows[0]["d"], json!(null));
    assert_eq!(r.rows[0]["t"], json!(null));
    assert_eq!(r.rows[0]["dt"], json!(null));
}
