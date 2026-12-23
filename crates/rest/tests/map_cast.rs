use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn map_cast_values_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    for (sql, status, value) in [
        (
            "SELECT MAP_GET(CAST(MAP_FROM_ARRAY([('1', 2)]) AS MAP<FLOAT64, STRING>), 1.0) AS v",
            StatusCode::OK,
            Some("2"),
        ),
        (
            "SELECT CAST(MAP_FROM_ARRAY([('1', 1), ('1.0', 2)]) AS MAP<FLOAT64, INT64>)",
            StatusCode::BAD_REQUEST,
            None,
        ),
    ] {
        let response = super::common::query(app.clone(), json!({"query":sql})).await;
        assert_eq!(response.status(), status);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        if let Some(value) = value {
            assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
            assert_eq!(body["rows"][0]["f"][0]["v"], value);
        }
    }
}
