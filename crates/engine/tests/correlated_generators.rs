use bq_engine::Engine;
use serde_json::json;

#[test]
fn generated_arrays_are_correlated_per_row() {
    let e = Engine::open(None).unwrap();
    let sql =
        "SELECT x,n FROM UNNEST([2,3]) n CROSS JOIN UNNEST(GENERATE_ARRAY(1,n)) x ORDER BY n,x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"n":2,"x":1}),
            json!({"n":2,"x":2}),
            json!({"n":3,"x":1}),
            json!({"n":3,"x":2}),
            json!({"n":3,"x":3})
        ]
    );
    assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
    let sql = "SELECT n*10 AS scaled,x FROM UNNEST([2,3]) n CROSS JOIN UNNEST(GENERATE_ARRAY(1,n)) x ORDER BY scaled,x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"scaled":20,"x":1}),
            json!({"scaled":20,"x":2}),
            json!({"scaled":30,"x":1}),
            json!({"scaled":30,"x":2}),
            json!({"scaled":30,"x":3})
        ]
    );
    let sql = "SELECT COUNT(*) AS n FROM UNNEST([2,3]) v CROSS JOIN UNNEST(GENERATE_ARRAY(1,v)) x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"n":5})]
    );
    let sql = "WITH t AS (SELECT 1 AS id, 2 AS n UNION ALL SELECT 2, 0 UNION ALL SELECT 3, CAST(NULL AS INT64) UNION ALL SELECT 4, 3) SELECT t.id, x FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(1,t.n)) x ORDER BY id,x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"x":1}),
            json!({"id":1,"x":2}),
            json!({"id":4,"x":1}),
            json!({"id":4,"x":2}),
            json!({"id":4,"x":3})
        ]
    );
    let sql = "WITH t AS (SELECT ? AS n) SELECT x,n FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(?,n)) x ORDER BY x";
    let config = json!({"parameterMode":"POSITIONAL", "queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"3"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]});
    assert_eq!(
        e.query("p", sql, &config).unwrap().rows,
        vec![json!({"n":3,"x":2}), json!({"n":3,"x":3})]
    );
    let sql = "WITH t AS (SELECT 1 AS id, 0 AS n UNION ALL SELECT 2, CAST(NULL AS INT64) UNION ALL SELECT 3, 1) SELECT id,x FROM t LEFT JOIN UNNEST(GENERATE_ARRAY(1,n)) x ON TRUE ORDER BY id";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"x":null}),
            json!({"id":2,"x":null}),
            json!({"id":3,"x":1})
        ]
    );
    let sql = "WITH t AS (SELECT CAST(1.5 AS FLOAT64) AS n) SELECT x FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(CAST(0.5 AS FLOAT64), n, CAST(0.5 AS FLOAT64))) x ORDER BY x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "FLOAT");
    assert_eq!(
        result.rows,
        vec![json!({"x":0.5}), json!({"x":1.0}), json!({"x":1.5})]
    );
    let sql = "WITH t AS (SELECT 1 AS id, DATE '2024-01-01' AS d, DATE '2024-01-03' AS e UNION ALL SELECT 2, DATE '2024-01-01', DATE '2024-01-02') SELECT t.id,x FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(1, DATE_DIFF(t.e,t.d,DAY))) x ORDER BY id,x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"x":1}),
            json!({"id":1,"x":2}),
            json!({"id":2,"x":1})
        ]
    );
    let sql = "WITH t AS (SELECT 2 AS n UNION ALL SELECT 3) SELECT t.n,x,y FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(1,t.n)) x JOIN UNNEST([1,3]) y ON x = y ORDER BY n,x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"n":2,"x":1,"y":1}),
            json!({"n":3,"x":1,"y":1}),
            json!({"n":3,"x":3,"y":3})
        ]
    );
}

#[test]
fn temporal_and_json_arrays_are_correlated_per_row() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT 1 AS id, DATE '2024-01-01' AS d UNION ALL SELECT 2, DATE '2024-01-03') SELECT id, x FROM t CROSS JOIN UNNEST(GENERATE_DATE_ARRAY(d, DATE_ADD(d, INTERVAL 1 DAY))) x ORDER BY id,x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][1]["type"], "DATE");
    assert_eq!(
        result.rows,
        vec![
            json!({"id":1,"x":"2024-01-01"}),
            json!({"id":1,"x":"2024-01-02"}),
            json!({"id":2,"x":"2024-01-03"}),
            json!({"id":2,"x":"2024-01-04"})
        ]
    );
    let sql = "WITH t AS (SELECT 1 AS id, TIMESTAMP '2024-01-01 00:00:00+00' AS d UNION ALL SELECT 2, TIMESTAMP '2024-01-02 00:00:00+00') SELECT id, UNIX_SECONDS(x) AS x FROM t CROSS JOIN UNNEST(GENERATE_TIMESTAMP_ARRAY(d, TIMESTAMP_ADD(d, INTERVAL 1 HOUR), INTERVAL 1 HOUR)) x ORDER BY id,x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"x":1704067200}),
            json!({"id":1,"x":1704070800}),
            json!({"id":2,"x":1704153600}),
            json!({"id":2,"x":1704157200})
        ]
    );
    let sql = "WITH t AS (SELECT 1 AS id, JSON '[1,2]' AS j UNION ALL SELECT 2, JSON '[3]') SELECT id, x FROM t CROSS JOIN UNNEST(JSON_QUERY_ARRAY(j)) x ORDER BY id,x";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(result.schema["fields"][1]["type"], "JSON");
    assert_eq!(
        result.rows,
        vec![
            json!({"id":1,"x":"1"}),
            json!({"id":1,"x":"2"}),
            json!({"id":2,"x":"3"})
        ]
    );
    let sql = "WITH t AS (SELECT 1 AS id, [STRUCT(11 AS v), STRUCT(12 AS v)] AS a UNION ALL SELECT 2, [STRUCT(21 AS v)]) SELECT t.id, JSON_VALUE(x,'$.v') AS v FROM t CROSS JOIN UNNEST(JSON_QUERY_ARRAY(TO_JSON(t.a))) x ORDER BY id,v";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"v":"11"}),
            json!({"id":1,"v":"12"}),
            json!({"id":2,"v":"21"})
        ]
    );
    let sql = "WITH t AS (SELECT 1 AS id, [STRUCT(11 AS v), STRUCT(12 AS v)] AS a UNION ALL SELECT 2, [STRUCT(21 AS v), STRUCT(22 AS v)]) SELECT t.id, JSON_VALUE(x,'$.v') AS v, y FROM t CROSS JOIN UNNEST(JSON_QUERY_ARRAY(TO_JSON(t.a))) x JOIN UNNEST([11,21]) y ON CAST(JSON_VALUE(x,'$.v') AS INT64) = y ORDER BY id";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"id":1,"v":"11","y":11}),
            json!({"id":2,"v":"21","y":21})
        ]
    );
}

#[test]
fn correlated_array_subquery_in_unnest() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT n,x FROM UNNEST([2,3]) n CROSS JOIN UNNEST(ARRAY(SELECT n+x FROM UNNEST([1,2]) x)) x ORDER BY n,x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"n":2,"x":3}),
            json!({"n":2,"x":4}),
            json!({"n":3,"x":4}),
            json!({"n":3,"x":5})
        ]
    );
    let sql = "SELECT n, x.v FROM UNNEST([1,2]) n CROSS JOIN UNNEST(ARRAY(SELECT STRUCT(n+x AS v) FROM UNNEST([1,2]) x WHERE x<=n)) x ORDER BY n,x.v";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"n":1,"v":2}),
            json!({"n":2,"v":3}),
            json!({"n":2,"v":4})
        ]
    );
    let sql = "SELECT n,x FROM UNNEST([0,2]) n LEFT JOIN UNNEST(ARRAY(SELECT n+x FROM UNNEST([1,2]) x WHERE x<=n)) x ON TRUE ORDER BY n,x";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![
            json!({"n":0,"x":null}),
            json!({"n":2,"x":3}),
            json!({"n":2,"x":4})
        ]
    );
    let sql = "SELECT n,x FROM UNNEST([2,3]) n CROSS JOIN UNNEST(ARRAY(SELECT n+x FROM UNNEST([?,?]) x)) x ORDER BY n,x";
    let params = json!({"parameterMode":"POSITIONAL","queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"1"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]});
    assert_eq!(
        e.query("p", sql, &params).unwrap().rows,
        vec![
            json!({"n":2,"x":3}),
            json!({"n":2,"x":4}),
            json!({"n":3,"x":4}),
            json!({"n":3,"x":5})
        ]
    );
}

#[test]
fn correlated_array_subqueries_in_comma_joins() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT a,b FROM UNNEST([1,2,3]) a, UNNEST(ARRAY(SELECT a+1 FROM UNNEST(['a','b','c']))) b ORDER BY a,b", &json!({})).unwrap();
    assert_eq!(result.rows.len(), 9);
    for row in &result.rows {
        let a = row["a"].as_i64().unwrap();
        assert_eq!(row["b"], a + 1);
    }
}
