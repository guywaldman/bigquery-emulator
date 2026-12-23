use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn bignumeric_integer_comparison_is_exact() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let query = "SELECT BIGNUMERIC '1.00000000000000000000000000000000000001' > 1 AS a, 1 < BIGNUMERIC '1.00000000000000000000000000000000000001' AS b, BIGNUMERIC '1.00000000000000000000000000000000000001' = 1 AS c, 1 != BIGNUMERIC '1.00000000000000000000000000000000000001' AS d, BIGNUMERIC '1.00000000000000000000000000000000000001' >= 1 AS e, 1 <= BIGNUMERIC '1.00000000000000000000000000000000000001' AS f, BIGNUMERIC '1.00000000000000000000000000000000000001' < 1 AS g, 1 > BIGNUMERIC '1.00000000000000000000000000000000000001' AS h";
    let response = super::common::query(app, json!({"query":query,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"true"},{"v":"true"},{"v":"false"},{"v":"true"},{"v":"true"},{"v":"true"},{"v":"false"},{"v":"false"}])
    );
}
