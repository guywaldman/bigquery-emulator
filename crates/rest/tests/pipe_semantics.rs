use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn pipe_scopes_windows_and_unpivot_preserve_values_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    for (query, names, rows) in [
        (
            "WITH kv AS (SELECT 1 AS k) SELECT (SELECT k FROM kv) AS before |> WITH kv AS (SELECT k+1 AS k FROM kv) |> CROSS JOIN kv",
            vec!["before", "k"],
            json!([{"f":[{"v":"1"},{"v":"2"}]}]),
        ),
        (
            "FROM (SELECT x FROM UNNEST([1,2,3]) x) |> WHERE RANK() OVER (ORDER BY x)=2",
            vec!["x"],
            json!([{"f":[{"v":"2"}]}]),
        ),
        (
            "FROM (SELECT 2000 AS year, 10 AS dogs, 12 AS cats) |> UNPIVOT (cnt FOR animal IN (dogs,cats)) |> ORDER BY cnt",
            vec!["year", "cnt", "animal"],
            json!([{"f":[{"v":"2000"},{"v":"10"},{"v":"dogs"}]},{"f":[{"v":"2000"},{"v":"12"},{"v":"cats"}]}]),
        ),
    ] {
        let (status, body) = super::common::query_json(app.clone(), json!({"query":query})).await;
        assert_eq!(status, StatusCode::OK, "{query}: {body}");
        assert_eq!(
            body["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            names
        );
        assert_eq!(body["rows"], rows, "{query}");
    }
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":"FROM (SELECT 1 AS a) |> UNION ALL BY NAME (SELECT 2 AS b)"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
