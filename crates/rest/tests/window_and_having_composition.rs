use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn window_and_having_composition() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, types, rows) in [
        (
            "SELECT x-ROW_NUMBER() OVER(ORDER BY x) v FROM UNNEST([2,3,4]) x ORDER BY x",
            vec!["INTEGER"],
            json!([{"f":[{"v":"1"}]},{"f":[{"v":"1"}]},{"f":[{"v":"1"}]}]),
        ),
        (
            "SELECT ABS(-(x-ROW_NUMBER() OVER(ORDER BY x))) AS v FROM UNNEST([2,3,4]) x ORDER BY x",
            vec!["INTEGER"],
            json!([{"f":[{"v":"1"}]},{"f":[{"v":"1"}]},{"f":[{"v":"1"}]}]),
        ),
        (
            "SELECT k,SUM(v) AS total FROM UNNEST([STRUCT('a' AS k,10 AS v),('b',1),('b',2),('c',5)]) GROUP BY k HAVING SUM(v)+COUNT(*)>4 ORDER BY SUM(v)+COUNT(*)",
            vec!["STRING", "INTEGER"],
            json!([{"f":[{"v":"b"},{"v":"3"}]},{"f":[{"v":"c"},{"v":"5"}]},{"f":[{"v":"a"},{"v":"10"}]}]),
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
        assert_eq!(status, StatusCode::OK, "{sql}: {body}");
        assert_eq!(
            body["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            types
        );
        assert_eq!(body["rows"], rows);
    }
}
