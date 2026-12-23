use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn assertions_run_before_later_filters() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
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
        let response = super::common::query(app.clone(), json!({"query":q})).await;
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                    .unwrap();
            assert_eq!(body["rows"], json!([{"f":[{"v":"2"}]},{"f":[{"v":"3"}]}]));
        }
    }
}
