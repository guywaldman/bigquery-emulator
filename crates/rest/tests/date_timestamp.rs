use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
#[tokio::test]
async fn timestamp_to_date_returns_utc_date() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let q = "SELECT DATE(TIMESTAMP '2016-12-05 12:41:09') AS a, CAST(TIMESTAMP '2016-12-05 23:59:59-02' AS DATE) AS b";
    let r = super::common::query(app, json!({"query":q})).await;
    assert_eq!(r.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(r.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"2016-12-05"},{"v":"2016-12-06"}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "DATE")
    );
}
