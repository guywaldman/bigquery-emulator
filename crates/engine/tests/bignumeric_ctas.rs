use bq_engine::Engine;
use serde_json::json;
#[test]
fn ctas_promotes_bignumeric_and_integer_literals() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let sql = "CREATE TABLE d.t AS SELECT CAST(1 AS INT64) AS row_id, CAST(NULL AS BIGNUMERIC) AS x UNION ALL SELECT 2, BIGNUMERIC '1e38' UNION ALL SELECT 3, -10";
    e.query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{e}"));
    let r = e
        .query("p", "SELECT x FROM d.t ORDER BY row_id", &json!({}))
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
    assert!(r.rows[0]["x"].is_null());
    assert_eq!(
        r.rows[1]["x"]["__bq_bignumeric"],
        "100000000000000000000000000000000000000"
    );
    assert_eq!(r.rows[2]["x"]["__bq_bignumeric"], "-10");
}
