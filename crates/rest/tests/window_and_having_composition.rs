use axum::http::StatusCode;
use serde_json::json;
#[tokio::test]
async fn window_and_having_composition() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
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
        let (status, body) = super::common::query_json(app.clone(), json!({"query":sql})).await;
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
