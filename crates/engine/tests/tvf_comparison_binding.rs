use bq_engine::Engine;
use serde_json::json;

#[test]
fn table_routine_binds_integer_comparison() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_routine("p", "d", json!({"routineReference":{"routineId":"r"},"routineType":"TABLE_VALUED_FUNCTION","arguments":[{"name":"threshold","dataType":{"typeKind":"INT64"}}],"definitionBody":"SELECT int_col, str_col FROM (UNNEST([1,2,3]) int_col JOIN (SELECT str_col FROM UNNEST(['one','two']) str_col) ON TRUE) WHERE int_col > threshold"})).unwrap();
    let result = e
        .query("p", "SELECT * FROM `p.d.r`(2) ORDER BY str_col", &json!({}))
        .unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"int_col":3,"str_col":"one"}),
            json!({"int_col":3,"str_col":"two"})
        ]
    );
}

#[test]
fn range_comparison_in_having() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT x, COUNT(x) AS n FROM (SELECT RANGE<DATE> '[2020-01-01, 2020-01-02)' x) GROUP BY x HAVING x > RANGE<DATE> '[UNBOUNDED, UNBOUNDED)'", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"x":{"start":"2020-01-01", "end":"2020-01-02"},"n":1})]
    );
}

#[test]
fn mixed_numeric_comparisons() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT n > i AS a, i < n AS b, n < f AS c, f > n AS d, n > f AS e, f < n AS g FROM (SELECT BIGNUMERIC '1.00000000000000000000000000000000000001' n, 1 i, CAST(1.5 AS FLOAT64) f)", &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":true,"b":true,"c":true,"d":true,"e":false,"g":false})]
    );
}

#[test]
fn mixed_numeric_comparisons_in_lambdas() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT ARRAY_OFFSETS(ARRAY<INT64>[0,1,2], e -> BIGNUMERIC '1.00000000000000000000000000000000000001' > e) AS a, ARRAY_OFFSETS(ARRAY<BIGNUMERIC>[0,1,1.00000000000000000000000000000000000001,2], e -> 1 < e) AS b", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":[0,1],"b":[2,3]})]);
}

#[test]
fn composed_and_volatile_comparisons() {
    let e = Engine::open(None).unwrap();
    let r = e.query("p", "SELECT (ABS(x - 3.0) < 0.5) = TRUE AS a, RAND() >= 0 AND RAND() < 1 AS b FROM (SELECT 3.0 AS x)", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"a":true,"b":true})]);
}
