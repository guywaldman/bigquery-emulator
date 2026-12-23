use bq_engine::Engine;
use serde_json::json;

#[test]
fn quantified_three_valued_comparisons() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT 2 = ANY (1, NULL, 2) AS a, 2 = ANY UNNEST([1,NULL]) AS b, 2 = ALL UNNEST(CAST([] AS ARRAY<INT64>)) AS c, 'abc' LIKE ANY ('x%', 'a%') AS d", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":true,"b":null,"c":true,"d":true})]
    );
    let result = engine.query("p", "SELECT CAST('NaN' AS FLOAT64) > ANY UNNEST([1.0, 2.0]) AS a, 'a_b' LIKE ANY (r'a\\_b') AS b", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":false,"b":true})]);
    let result = engine.query("p", "SELECT [1,NULL] < ANY ([1,2]) AS a, [0,NULL] < ANY ([1,2]) AS b, [2,NULL] < ANY ([1,2]) AS c, [1,2] < ANY ([1,3]) AS d", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":null,"b":true,"c":false,"d":true})]
    );
    let result = engine.query("p", "SELECT [NULL] > ANY ([1],[2],[3]) AS a, [1] > ANY ([1],[NULL],[1]) AS b, [1] > ANY ([0],[NULL],[2]) AS c", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"a":null,"b":null,"c":true})]);
}

#[test]
fn quantified_struct_subqueries_compare_by_position() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT STRUCT(1, 'a') = ALL (SELECT AS STRUCT 1 AS a, 'a' AS b UNION ALL SELECT AS STRUCT 2, 'b') AS a, STRUCT(NULL) = ANY (SELECT AS STRUCT 1 UNION ALL SELECT AS STRUCT 2) AS b, STRUCT(1) != ALL (SELECT AS STRUCT 2 UNION ALL SELECT AS STRUCT NULL) AS c";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":false,"b":null,"c":null})]
    );
    let empty = "SELECT STRUCT(1) = ALL (SELECT AS STRUCT 1 WHERE FALSE) AS v";
    assert_eq!(
        e.query("p", empty, &json!({})).unwrap().rows,
        vec![json!({"v":true})]
    );
    let function = "SELECT STRUCT(1) = ANY (SELECT AS STRUCT ABS(-1)) AS v";
    assert_eq!(
        e.query("p", function, &json!({})).unwrap().rows,
        vec![json!({"v":true})]
    );
    let invalid = "SELECT STRUCT(1) = ALL (SELECT AS STRUCT 1 UNION ALL SELECT AS STRUCT 'x')";
    assert!(e.query("p", invalid, &json!({})).is_err());
}
