use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn dynamic_json_and_nonfinite_analytic_pipelines() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, types, rows) in [
        (
            "WITH source AS (SELECT n, TO_JSON_STRING([STRUCT(n AS k, n*10 AS v), STRUCT(n+1 AS k, n*100 AS v)]) AS payload FROM UNNEST([1,2]) n), docs AS (SELECT n, PARSE_JSON(payload) AS doc FROM source) SELECT n, SUM(CAST(JSON_VALUE(item, '$.v') AS INT64)) AS total FROM docs CROSS JOIN UNNEST(JSON_QUERY_ARRAY(doc)) AS item GROUP BY n ORDER BY n",
            vec!["INTEGER", "INTEGER"],
            json!([["1", "110"], ["2", "220"]]),
        ),
        (
            "WITH t AS (SELECT x, CASE WHEN x=1 THEN IEEE_DIVIDE(0.0,0.0) WHEN x=2 THEN IEEE_DIVIDE(1.0,0.0) ELSE CAST(x AS FLOAT64) END AS v FROM UNNEST([1,2,3]) x), w AS (SELECT x, v, SUM(v) OVER (ORDER BY x ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS running FROM t) SELECT x, IS_NAN(v) AS nan, IS_INF(v) AS inf, IS_NAN(running) AS running_nan FROM w ORDER BY x",
            vec!["INTEGER", "BOOLEAN", "BOOLEAN", "BOOLEAN"],
            json!([
                ["1", "true", "false", "true"],
                ["2", "false", "true", "true"],
                ["3", "false", "false", "true"]
            ]),
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"query":sql}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            types
        );
        let actual: Vec<Vec<Value>> = body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                r["f"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v["v"].clone())
                    .collect()
            })
            .collect();
        assert_eq!(json!(actual), rows);
    }
}
