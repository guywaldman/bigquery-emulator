use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn null_concat_and_numeric_window_keep_types() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (sql, typ, expected) in [
        ("SELECT CONCAT('aaa', NULL) AS v", "STRING", Value::Null),
        (
            "SELECT CORR(x,y) OVER () AS v FROM (SELECT 1 AS x, 1 AS y)",
            "FLOAT",
            Value::Null,
        ),
        (
            "SELECT MIN(v) OVER (ORDER BY i) AS v FROM (SELECT 1 i, CAST(NULL AS NUMERIC) v UNION ALL SELECT 2, 3.5 UNION ALL SELECT 3, -1.230000001) ORDER BY i DESC LIMIT 1",
            "NUMERIC",
            json!("-1.230000001"),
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
        assert_eq!(response.status(), StatusCode::OK, "{sql}");
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["schema"]["fields"][0]["type"], typ, "{sql}: {body}");
        assert_eq!(body["rows"][0]["f"][0]["v"], expected, "{sql}: {body}");
    }
}
