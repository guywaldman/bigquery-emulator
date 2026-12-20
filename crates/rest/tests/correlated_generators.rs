use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn correlated_arrays_preserve_rows_and_types() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, expected) in [
        (
            "SELECT a,b FROM UNNEST([1,2,3]) a, UNNEST(ARRAY(SELECT a+1 FROM UNNEST(['a','b','c']))) b ORDER BY a,b",
            json!([
                ["1", "2"],
                ["1", "2"],
                ["1", "2"],
                ["2", "3"],
                ["2", "3"],
                ["2", "3"],
                ["3", "4"],
                ["3", "4"],
                ["3", "4"]
            ]),
        ),
        (
            "SELECT n,x FROM UNNEST([2,3]) n CROSS JOIN UNNEST(ARRAY(SELECT n+x FROM UNNEST([1,2]) x)) x ORDER BY n,x",
            json!([["2", "3"], ["2", "4"], ["3", "4"], ["3", "5"]]),
        ),
        (
            "WITH t AS (SELECT 2 AS n UNION ALL SELECT 3) SELECT t.n,x,y FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(1,t.n)) x JOIN UNNEST([1,3]) y ON x = y ORDER BY n,x",
            json!([["2", "1", "1"], ["3", "1", "1"], ["3", "3", "3"]]),
        ),
        (
            "WITH t AS (SELECT 1 AS id, [STRUCT(11 AS v), STRUCT(12 AS v)] AS a UNION ALL SELECT 2, [STRUCT(21 AS v)]) SELECT t.id, JSON_VALUE(x,'$.v') AS v FROM t CROSS JOIN UNNEST(JSON_QUERY_ARRAY(TO_JSON(t.a))) x ORDER BY id,v",
            json!([["1", "11"], ["1", "12"], ["2", "21"]]),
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
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
        let rows: Vec<Vec<Value>> = body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row["f"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|field| field["v"].clone())
                    .collect()
            })
            .collect();
        assert_eq!(json!(rows), expected);
    }
    let body = json!({"query":"WITH t AS (SELECT ? AS n) SELECT x,n FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(?,n)) x ORDER BY x", "parameterMode":"POSITIONAL", "queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"3"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]});
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"2"},{"v":"3"}]},{"f":[{"v":"3"},{"v":"3"}]}])
    );
}
