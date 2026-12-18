use bq_engine::Engine;
use serde_json::json;

#[test]
fn struct_in_unnest_uses_three_valued_field_equality() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT (1, ('this', NULL)) IN UNNEST([(1,('that',3)),(1,('this',3))]) AS a, (1,('this',NULL)) IN UNNEST([(1,('that',3)),(2,('this',3))]) AS b, (1,('this',3)) IN UNNEST([(1,('that',3)),(1,('this',NULL))]) AS c, (1,('this',3)) NOT IN UNNEST([(1,('this',3)),(1,('this',NULL))]) AS d";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":null,"b":false,"c":null,"d":false})]
    );
    let q = "SELECT (1,2) IN UNNEST(ARRAY<STRUCT<a INT64,b INT64>>[]) AS a, CAST(NULL AS STRUCT<INT64,INT64>) IN UNNEST(ARRAY<STRUCT<a INT64,b INT64>>[]) AS b, (1,2) IN UNNEST([STRUCT(1 AS a,2 AS b)]) AS c, (1,2) IN UNNEST([STRUCT(1 AS a,CAST(NULL AS INT64) AS b)]) AS d";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"a":false,"b":false,"c":true,"d":null})]
    );
    let q = "SELECT ('test', [1,2]) IN UNNEST([('test',[1,2]), ('test',[1,2,3])]) AS v";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"v":true})]
    );
    let q = "SELECT (1,__bq_struct_in_l) IN UNNEST([(1,CAST(NULL AS INT64))]) AS v, '__bq_struct_in_l' AS marker FROM (SELECT 2 AS __bq_struct_in_l)";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"v":null,"marker":"__bq_struct_in_l"})]
    );
}
