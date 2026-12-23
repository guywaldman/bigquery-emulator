use bq_engine::Engine;
use serde_json::json;

#[test]
fn numeric_union_coerces_exact_scientific_literals() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT x FROM (SELECT CAST(NULL AS NUMERIC) AS x UNION ALL SELECT 1e-9 UNION ALL SELECT 9.007199254740993e15 UNION ALL SELECT 99999999999999999999999999999.999999999) WHERE x IS NOT NULL ORDER BY x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "NUMERIC");
    assert_eq!(
        result.rows,
        vec![
            json!({"x":"0.000000001"}),
            json!({"x":"9007199254740993.000000000"}),
            json!({"x":"99999999999999999999999999999.999999999"})
        ]
    );
    let sql = "SELECT x FROM (SELECT NUMERIC '1' AS x UNION ALL SELECT 1e-10) ORDER BY x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().schema["fields"][0]["type"],
        "FLOAT"
    );
}
