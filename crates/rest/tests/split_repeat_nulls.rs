use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn split_and_repeat_follow_null_and_error_semantics() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (query, status) in [
        (
            "SELECT SPLIT('x',NULL) a, REPEAT(NULL,10) b",
            StatusCode::OK,
        ),
        ("SELECT REPEAT('x',-1)", StatusCode::BAD_REQUEST),
        ("SELECT REPEAT('é',5242881)", StatusCode::BAD_REQUEST),
    ] {
        let response = super::common::query(app.clone(), json!({"query":query})).await;
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                    .unwrap();
            assert_eq!(body["rows"][0]["f"], json!([{"v":[]},{"v":null}]));
            assert!(
                body["schema"]["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|f| f["type"] == "STRING")
            );
        }
    }
}
