use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn invalid_time_zones_have_distinct_sanitized_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, expected) in [
        (
            "SELECT EXTRACT(DATE FROM TIMESTAMP '2017-01-01' AT TIME ZONE '')",
            "Invalid empty time zone",
        ),
        (
            "SELECT EXTRACT(DATE FROM TIMESTAMP '2017-01-01' AT TIME ZONE 'secret-invalid-zone')",
            "Invalid time zone",
        ),
        (
            "SELECT EXTRACT(DATE FROM TIMESTAMP '2017-01-01' AT TIME ZONE '+ab:cd')",
            "Invalid time zone",
        ),
    ] {
        let response =
            super::common::query(app.clone(), json!({"query":sql,"useLegacySql":false})).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["error"]["message"], expected);
        assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
    }
}
