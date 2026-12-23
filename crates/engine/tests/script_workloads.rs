use bq_engine::Engine;
use serde_json::json;

#[test]
fn typed_udf_with_correlated_json_aggregate() {
    let engine = Engine::open(None).unwrap();
    let sql = r#"CREATE TEMP FUNCTION qty(x INT64, factor INT64) AS (x*factor); WITH source AS (SELECT JSON '{"items":[{"v":2},{"v":3}]}' j) SELECT SUM(qty(LAX_INT64(JSON_QUERY(v,'$.v')),2)) total, COUNT(*) n FROM source, UNNEST(JSON_QUERY_ARRAY(j,'$.items')) v;"#;
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"total":10,"n":2})]);
}

#[test]
fn nested_cte_can_read_script_variables() {
    let engine = Engine::open(None).unwrap();
    let sql = "DECLARE x INT64 DEFAULT 3; DECLARE result INT64; SET result=(WITH vals AS (SELECT v FROM UNNEST([1,2,3]) v) SELECT SUM(v*x) FROM vals); SELECT result AS result;";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"result":18})]);
}

#[test]
fn nested_cte_and_correlated_variable_scope() {
    let engine = Engine::open(None).unwrap();
    let sql = "DECLARE x INT64 DEFAULT 4; DECLARE outv INT64 DEFAULT 0; BEGIN DECLARE y INT64 DEFAULT 3; SET outv=(WITH vals AS (SELECT v FROM UNNEST([1,2,3]) v) SELECT SUM(v*y) FROM vals); END; SELECT x AS x,outv AS outv,STRUCT(x AS x,outv AS outv) pair,(SELECT COUNTIF(v>x) FROM UNNEST([2,4,6]) v) AS above;";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"x":4,"outv":18,"pair":{"x":4,"outv":18},"above":1})]
    );
}

#[test]
fn nested_cte_columns_shadow_variables() {
    let engine = Engine::open(None).unwrap();
    let sql = "DECLARE x INT64 DEFAULT 3; DECLARE result INT64; SET result=(WITH vals AS (SELECT 10 AS x UNION ALL SELECT 20) SELECT SUM(x) FROM vals); SELECT result AS result;";
    let result = engine.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"result":30})]);
}

#[test]
fn correlated_json_in_script_matches_query() {
    let engine = Engine::open(None).unwrap();
    let query = r#"WITH source AS (SELECT JSON '{"items":[1,2]}' j) SELECT COUNT(*) AS n FROM source, UNNEST(JSON_QUERY_ARRAY(j,'$.items')) v"#;
    for sql in [
        query.to_owned(),
        format!("SELECT 1; {query}"),
        format!("DECLARE x INT64; {query}"),
    ] {
        let result = engine.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows, vec![json!({"n":2})]);
    }
}
