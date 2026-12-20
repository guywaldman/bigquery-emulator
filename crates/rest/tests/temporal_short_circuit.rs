use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn unix_seconds_short_circuits_unselected_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (query, status) in [
        (
            "SELECT IF(TRUE,42,UNIX_SECONDS(PARSE_TIMESTAMP('%F','invalid'))) AS v",
            StatusCode::OK,
        ),
        (
            "SELECT IF(FALSE,42,UNIX_SECONDS(PARSE_TIMESTAMP('%F','invalid'))) AS v",
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response =
            super::common::query(app.clone(), json!({"query":query,"useLegacySql":false})).await;
        assert_eq!(response.status(), status);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        if status == StatusCode::OK {
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["rows"][0]["f"][0]["v"], "42");
        }
    }
}
