use bq_engine::Engine;
use serde_json::json;

#[test]
fn struct_array_alias_exposes_fields_and_value() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT * FROM UNNEST([STRUCT(1 AS a, 'x' AS b), STRUCT(2, 'y')]) AS r) SELECT * FROM t ORDER BY a";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":1,"b":"x"}), json!({"a":2,"b":"y"})]
    );
    let sql = "SELECT r AS value, r.a AS a FROM UNNEST([STRUCT(1 AS a, 'x' AS b)]) AS r";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"value":{"a":1,"b":"x"},"a":1})]
    );
    let sql = "SELECT * FROM UNNEST(ARRAY<STRUCT<a INT64>>[STRUCT(1),STRUCT(2)]) AS r ORDER BY a";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":1}), json!({"a":2})]
    );
}

#[test]
fn struct_arrays_keep_scalar_elements_in_quantified_comparisons() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT STRUCT(1, 'a') = ALL UNNEST([STRUCT(1, 'a'),STRUCT(2, 'b')]) AS a, STRUCT(1) = ANY (STRUCT(1), STRUCT(2)) AS b, STRUCT(1) != ALL UNNEST([STRUCT(2),STRUCT(NULL)]) AS c";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"a":false,"b":true,"c":null})]
    );
}
