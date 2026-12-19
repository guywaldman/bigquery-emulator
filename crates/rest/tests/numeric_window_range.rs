use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn numeric_range_frame_preserves_extremes_and_peers() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT COUNT(*) OVER (ORDER BY x RANGE BETWEEN NUMERIC '99999999999999999999999999999.999999999' PRECEDING AND CURRENT ROW) AS n FROM UNNEST([NUMERIC '-99999999999999999999999999999.999999999', NUMERIC '0', NUMERIC '99999999999999999999999999999.999999998', NUMERIC '99999999999999999999999999999.999999999']) AS x ORDER BY x";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"}]},{"f":[{"v":"2"}]},{"f":[{"v":"2"}]},{"f":[{"v":"3"}]}])
    );
}
