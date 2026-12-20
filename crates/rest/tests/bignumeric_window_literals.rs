use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn bignumeric_window_preserves_precision() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let query = "SELECT MIN(value) OVER (ORDER BY row_id) AS v FROM (SELECT 1 row_id, CAST(NULL AS BIGNUMERIC) value UNION ALL SELECT 2, 0 UNION ALL SELECT 3, -1.23000000000000000000000000000000000001) ORDER BY row_id";
    let response = super::common::query(app, json!({"query":query,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(
        body["rows"][2]["f"][0]["v"],
        "-1.23000000000000000000000000000000000001"
    );
}
