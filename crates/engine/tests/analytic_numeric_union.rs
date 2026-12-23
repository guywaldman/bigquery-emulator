use bq_engine::Engine;
use serde_json::json;
#[test]
fn decimal_literals_keep_numeric_union_and_window_precision() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT row_id, MIN(value) OVER(ORDER BY row_id) AS v FROM (SELECT 1 row_id, CAST(NULL AS NUMERIC) value UNION ALL SELECT 2, 0 UNION ALL SELECT 3, 3.5 UNION ALL SELECT 4, -1.230000001 UNION ALL SELECT 5, CAST('99999999999999999999999999999.999999999' AS NUMERIC) UNION ALL SELECT 6, CAST('-99999999999999999999999999999.999999999' AS NUMERIC)) ORDER BY row_id";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][1]["type"], "NUMERIC");
    assert_eq!(r.rows[3]["v"], "-1.230000001");
    assert_eq!(r.rows[5]["v"], "-99999999999999999999999999999.999999999");
    let r = e
        .query(
            "p",
            "SELECT CAST(1 AS NUMERIC) AS v UNION ALL SELECT CAST(3.5 AS FLOAT64)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.schema["fields"][0]["type"], "FLOAT");
}
