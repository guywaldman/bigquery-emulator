use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn map_errors_are_distinct_and_do_not_expose_keys() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, expected) in [
        (
            "SELECT MAP_FROM_ARRAY([('secret',1),('secret',2)])",
            "Duplicate map key",
        ),
        (
            "SELECT MAP_INSERT(MAP_FROM_ARRAY([('a',1)]), 'secret',2,'secret',3)",
            "Duplicate map key argument",
        ),
        (
            "SELECT MAP_INSERT(MAP_FROM_ARRAY([('secret',1)]), 'secret',2)",
            "Map key already exists",
        ),
        (
            "SELECT MAP_REPLACE(MAP_FROM_ARRAY([('a',1)]), 'secret',2)",
            "Map key does not exist",
        ),
        (
            "SELECT MAP_FROM_ARRAY([('a',1)])[KEY('secret')]",
            "Map key not found",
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
        assert!(!body.to_string().contains("secret"));
    }
}
