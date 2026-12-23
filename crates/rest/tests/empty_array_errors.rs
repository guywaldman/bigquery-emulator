use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn first_and_last_identify_empty_array_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, expected) in [
        (
            "SELECT ARRAY_FIRST(CAST([] AS ARRAY<INT64>))",
            "ARRAY_FIRST cannot get the first element of an empty array",
        ),
        (
            "SELECT ARRAY_LAST(CAST([] AS ARRAY<INT64>))",
            "ARRAY_LAST cannot get the last element of an empty array",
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
    let response=super::common::query(app, json!({"query":"SELECT SAFE.ARRAY_FIRST(CAST([] AS ARRAY<INT64>)) a, ARRAY_LAST([1,2]) b","useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"], json!([{"v":null},{"v":"2"}]));
}
