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
