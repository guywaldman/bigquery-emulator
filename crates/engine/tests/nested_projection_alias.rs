use bq_engine::Engine;
use serde_json::json;

#[test]
fn nested_set_operation_preserves_parameters_and_column_names() {
    let e = Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"11"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"22"}}]});
    let q = "WITH q AS (SELECT ? n) SELECT s.a,s.b FROM (SELECT STRUCT(n AS a,111 AS b) s FROM q UNION ALL SELECT STRUCT(? AS c,222 AS d)) ORDER BY s.a";
    let r = e.query("p", q, &config).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":11,"b":111}), json!({"a":22,"b":222})]
    );
    assert_eq!(r.schema["fields"][0]["name"], "a");
    assert_eq!(r.schema["fields"][1]["name"], "b");
}

#[test]
fn having_alias_controls_keep_aggregate_scope_and_parameters() {
    let e = Engine::open(None).unwrap();
    let config = json!({"queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}}]});
    let r = e
        .query(
            "p",
            "SELECT x AS k,SUM(x+?) AS x FROM UNNEST([1,1,2,2]) x GROUP BY k HAVING x>4 ORDER BY k",
            &config,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"k":2,"x":6})]);
    let r = e
        .query(
            "p",
            "SELECT x AS k,SUM(x) AS x FROM UNNEST([1,1,2,2]) x GROUP BY k HAVING SUM(x)>2",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"k":2,"x":4})]);
    let r=e.query("p","SELECT x k,SUM(x) n,ROW_NUMBER() OVER(ORDER BY x) rn FROM UNNEST([1,1,2,2]) x GROUP BY k HAVING n>2 ORDER BY k", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"k":2,"n":4,"rn":1})]);
    let r=e.query("p","SELECT x k,SUM(x) n FROM UNNEST([1,1,2,2]) x GROUP BY k HAVING n>1 ORDER BY SUM(x) DESC", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"k":2,"n":4}), json!({"k":1,"n":2})]);
}
