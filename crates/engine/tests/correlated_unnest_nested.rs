use bq_engine::Engine;
use serde_json::json;

#[test]
fn correlated_struct_field_in_nested_aggregate() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT SUM((SELECT SUM(v) FROM UNNEST(items))) AS v FROM UNNEST([STRUCT([STRUCT(20 AS v),STRUCT(22 AS v)] AS items)])";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"v":42})]);
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    let sql = "SELECT SUM((SELECT SUM(v) FROM UNNEST(items))) AS v FROM UNNEST([STRUCT([STRUCT(10 AS v)] AS items),STRUCT([STRUCT(12 AS v),STRUCT(20 AS v)] AS items)])";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"v":42})]
    );
    assert_eq!(
        e.query("p", "SELECT SUM(x) AS v FROM UNNEST([1,2,3]) x", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":6})]
    );
}

#[test]
fn generated_grid_survives_subsequent_join() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT n FROM UNNEST([2,3]) n), expanded AS (SELECT n,x FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(1,n)) x), lookup AS (SELECT 2 AS x,42 AS v) SELECT SUM(COALESCE(v,0)) AS result FROM expanded LEFT JOIN lookup USING(x)";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"result":84})]);
    assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    let config = json!({"parameterMode":"POSITIONAL","queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"3"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]});
    let sql = "WITH t AS (SELECT ? AS n), expanded AS (SELECT n,x FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(?,n)) x) SELECT SUM(x) AS v FROM expanded";
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"v":5})]
    );
}
