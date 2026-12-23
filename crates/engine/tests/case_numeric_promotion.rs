use bq_engine::Engine;
use serde_json::json;

#[test]
fn case_and_extrema_use_common_bignumeric_type() {
    let e = Engine::open(None).unwrap();
    for (condition, expected) in [("1", "1"), ("2", "2.5"), ("3", "10.123456789123456789")] {
        let sql = format!(
            "SELECT CASE {condition} WHEN 1 THEN 1 WHEN 2 THEN NUMERIC '2.5' ELSE BIGNUMERIC '10.123456789123456789' END AS v,TYPEOF(CASE {condition} WHEN 1 THEN 1 WHEN 2 THEN NUMERIC '2.5' ELSE BIGNUMERIC '10.123456789123456789' END) AS t"
        );
        let r = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows[0]["v"]["__bq_bignumeric"], expected);
        assert_eq!(r.rows[0]["t"], "BIGNUMERIC");
        assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
    }
    let r = e.query("p", "SELECT LEAST(2,BIGNUMERIC '10') AS l,GREATEST(-2,BIGNUMERIC '-10') AS g,LEAST(1,BIGNUMERIC '2',NULL) AS n,TYPEOF(LEAST(1,BIGNUMERIC '2')) AS t", &json!({})).unwrap();
    assert_eq!(r.rows[0]["l"]["__bq_bignumeric"], "2");
    assert_eq!(r.rows[0]["g"]["__bq_bignumeric"], "-2");
    assert!(r.rows[0]["n"].is_null());
    assert_eq!(r.rows[0]["t"], "BIGNUMERIC");
    assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
    let r = e
        .query(
            "p",
            "SELECT LEAST(a,b) AS v FROM (SELECT 2 AS a,BIGNUMERIC '10' AS b)",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows[0]["v"]["__bq_bignumeric"], "2");
    let r = e.query("p", "SELECT LEAST(NULL,BIGNUMERIC '2') AS n,LEAST(1.5,BIGNUMERIC '2') AS f,TYPEOF(LEAST(1.5,BIGNUMERIC '2')) AS t", &json!({})).unwrap();
    assert!(r.rows[0]["n"].is_null());
    assert_eq!(r.rows[0]["f"], 1.5);
    assert_eq!(r.rows[0]["t"], "FLOAT64");
    for (branch, expected) in [("1", "1"), ("2", "2.5"), ("3", "10.123456789123456789")] {
        let sql = format!(
            "SELECT CASE {branch} WHEN 1 THEN a WHEN 2 THEN n ELSE b END AS v,TYPEOF(CASE {branch} WHEN 1 THEN a WHEN 2 THEN n ELSE b END) AS t FROM (SELECT 1 AS a,NUMERIC '2.5' AS n,BIGNUMERIC '10.123456789123456789' AS b)"
        );
        let r = e
            .query("p", &sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert_eq!(r.rows[0]["v"]["__bq_bignumeric"], expected);
        assert_eq!(r.rows[0]["t"], "BIGNUMERIC");
    }
    let r = e.query("p", "SELECT CASE WHEN FALSE THEN b ELSE f END AS v,TYPEOF(CASE WHEN FALSE THEN b ELSE f END) AS t FROM (SELECT BIGNUMERIC '2' AS b,1.5 AS f)", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":1.5,"t":"FLOAT64"})]);
    assert_eq!(r.schema["fields"][0]["type"], "FLOAT");
    let r = e
        .query(
            "p",
            "SELECT CASE WHEN FALSE THEN b ELSE NULL END AS v FROM (SELECT BIGNUMERIC '2' AS b)",
            &json!({}),
        )
        .unwrap();
    assert!(r.rows[0]["v"].is_null());
    assert_eq!(r.schema["fields"][0]["type"], "BIGNUMERIC");
}
