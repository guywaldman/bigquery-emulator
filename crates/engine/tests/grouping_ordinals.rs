use bq_engine::Engine;
use serde_json::json;

#[test]
fn grouping_set_ordinals_resolve_projection_with_null_flags() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT a, b, GROUPING(a) AS ga, GROUPING(b) AS gb, COUNT(*) AS n FROM (SELECT 1 AS a, 'x' AS b UNION ALL SELECT NULL, 'y') GROUP BY GROUPING SETS(1, 2, (1, 2)) ORDER BY ga, gb, a, b";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":null,"b":"y","ga":0,"gb":0,"n":1}),
            json!({"a":1,"b":"x","ga":0,"gb":0,"n":1}),
            json!({"a":null,"b":null,"ga":0,"gb":1,"n":1}),
            json!({"a":1,"b":null,"ga":0,"gb":1,"n":1}),
            json!({"a":null,"b":"x","ga":1,"gb":0,"n":1}),
            json!({"a":null,"b":"y","ga":1,"gb":0,"n":1})
        ]
    );
}

#[test]
fn grouping_flags_in_having_and_arithmetic_remain_native() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT a, GROUPING(a) - 1 AS g FROM (SELECT 1 AS a UNION ALL SELECT NULL) GROUP BY GROUPING SETS(a,()) HAVING GROUPING(a) = 0 ORDER BY a";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":null,"g":-1}), json!({"a":1,"g":-1})]
    );
}
