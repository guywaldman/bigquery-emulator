use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn first_and_last_identify_empty_array_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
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
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":sql,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["error"]["message"], expected);
        assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
    }
    let response=app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type","application/json").body(Body::from(json!({"query":"SELECT SAFE.ARRAY_FIRST(CAST([] AS ARRAY<INT64>)) a, ARRAY_LAST([1,2]) b","useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"], json!([{"v":null},{"v":"2"}]));
}
