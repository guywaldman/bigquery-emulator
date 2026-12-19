use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn assertions_run_before_later_filters() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (q, status) in [
        (
            "SELECT x FROM UNNEST([1,2,3]) x |> ASSERT x>0 |> WHERE x>1 |> ORDER BY x",
            StatusCode::OK,
        ),
        (
            "SELECT x FROM UNNEST([1,2,3]) x |> ASSERT x>1 |> WHERE x>1",
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"query":q}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                    .unwrap();
            assert_eq!(body["rows"], json!([{"f":[{"v":"2"}]},{"f":[{"v":"3"}]}]));
        }
    }
}
