use bq_engine::Engine;
use serde_json::json;

#[test]
fn grouping_sets_ordinal_resolves_arithmetic_projection() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT x+1 AS n, GROUPING(x+1) AS g, COUNT(*) AS c FROM UNNEST([1, 1, 2]) x GROUP BY GROUPING SETS(1, x+1, n) ORDER BY n, g", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"n":2,"g":0,"c":2}),
            json!({"n":2,"g":0,"c":2}),
            json!({"n":2,"g":0,"c":2}),
            json!({"n":3,"g":0,"c":1}),
            json!({"n":3,"g":0,"c":1}),
            json!({"n":3,"g":0,"c":1})
        ]
    );
}

#[test]
fn grouped_base_drives_derived_ordinal() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT a, a+1 AS n, COUNT(*) AS c FROM (SELECT 1 AS a UNION ALL SELECT 2) t GROUP BY GROUPING SETS(a, 2) ORDER BY a, n", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":null,"n":null,"c":1}),
            json!({"a":null,"n":null,"c":1}),
            json!({"a":1,"n":2,"c":1}),
            json!({"a":2,"n":3,"c":1})
        ]
    );
}
