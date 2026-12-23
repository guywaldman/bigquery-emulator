use bq_engine::Engine;
use serde_json::json;

#[test]
fn dynamic_json_roundtrip_and_lateral_aggregation() {
    let engine = Engine::open(None).unwrap();
    let sql = "WITH source AS (SELECT n, TO_JSON_STRING([STRUCT(n AS k, n*10 AS v), STRUCT(n+1 AS k, n*100 AS v)]) AS payload FROM UNNEST([1,2]) n), docs AS (SELECT n, PARSE_JSON(payload) AS doc FROM source) SELECT n, SUM(CAST(JSON_VALUE(item, '$.v') AS INT64)) AS total FROM docs CROSS JOIN UNNEST(JSON_QUERY_ARRAY(doc)) AS item GROUP BY n ORDER BY n";
    let result = engine
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    assert_eq!(
        result.rows,
        vec![json!({"n":1,"total":110}), json!({"n":2,"total":220})]
    );
}

#[test]
fn analytic_pipeline_composes_nonfinite_values() {
    let engine = Engine::open(None).unwrap();
    let sql = "WITH t AS (SELECT x, CASE WHEN x=1 THEN IEEE_DIVIDE(0.0,0.0) WHEN x=2 THEN IEEE_DIVIDE(1.0,0.0) ELSE CAST(x AS FLOAT64) END AS v FROM UNNEST([1,2,3]) x), w AS (SELECT x, v, SUM(v) OVER (ORDER BY x ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS running FROM t) SELECT x, IS_NAN(v) AS nan, IS_INF(v) AS inf, IS_NAN(running) AS running_nan FROM w ORDER BY x";
    let result = engine
        .query("p", sql, &json!({}))
        .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    assert_eq!(
        result.rows,
        vec![
            json!({"x":1,"nan":true,"inf":false,"running_nan":true}),
            json!({"x":2,"nan":false,"inf":true,"running_nan":true}),
            json!({"x":3,"nan":false,"inf":false,"running_nan":true})
        ]
    );
}
