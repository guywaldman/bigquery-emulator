use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn map_cast_values_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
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
