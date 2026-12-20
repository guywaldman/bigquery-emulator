use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn numeric_range_frame_preserves_extremes_and_peers() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let sql = "SELECT COUNT(*) OVER (ORDER BY x RANGE BETWEEN NUMERIC '99999999999999999999999999999.999999999' PRECEDING AND CURRENT ROW) AS n FROM UNNEST([NUMERIC '-99999999999999999999999999999.999999999', NUMERIC '0', NUMERIC '99999999999999999999999999999.999999998', NUMERIC '99999999999999999999999999999.999999999']) AS x ORDER BY x";
    let response = super::common::query(app, json!({"query":sql})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"}]},{"f":[{"v":"2"}]},{"f":[{"v":"2"}]},{"f":[{"v":"3"}]}])
    );
}
