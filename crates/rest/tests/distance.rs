use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn vector_distance_values_and_types() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, expected) in [
        ("SELECT EUCLIDEAN_DISTANCE([0.0,0.0],[3.0,4.0]) AS d", "5.0"),
        ("SELECT COSINE_DISTANCE([1.0,0.0],[0.0,1.0]) AS d", "1.0"),
        (
            "SELECT EUCLIDEAN_DISTANCE([STRUCT(1 AS dimension,3.0 AS magnitude)],[STRUCT(2 AS dimension,4.0 AS magnitude)]) AS d",
            "5.0",
        ),
    ] {
        let response =
            super::common::query(app.clone(), json!({"query":sql,"useLegacySql":false})).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["rows"][0]["f"][0]["v"], expected);
        assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    }
}

#[tokio::test]
async fn extreme_vector_distances_and_safe_overflow() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, status) in [
        (
            "SELECT COSINE_DISTANCE([1.79e308,1.79e308],[1.79e308,1.79e308]) AS d",
            StatusCode::OK,
        ),
        (
            "SELECT SAFE.EUCLIDEAN_DISTANCE([1e308,1e308],[-1e308,-1e308]) AS d",
            StatusCode::OK,
        ),
        (
            "SELECT EUCLIDEAN_DISTANCE([1e308,1e308],[-1e308,-1e308]) AS d",
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response =
            super::common::query(app.clone(), json!({"query":sql,"useLegacySql":false})).await;
        assert_eq!(response.status(), status);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        if sql.contains("COSINE") {
            assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
            assert!(
                body["rows"][0]["f"][0]["v"]
                    .as_str()
                    .unwrap()
                    .parse::<f64>()
                    .unwrap()
                    .abs()
                    < 1e-12
            );
        } else if sql.contains("SAFE.") {
            assert!(body["rows"][0]["f"][0]["v"].is_null());
        }
    }
}
