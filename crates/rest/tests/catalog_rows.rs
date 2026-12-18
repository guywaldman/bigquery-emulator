use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn get_table_reports_current_count_without_counting_views() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"n":1}), json!({"n":2})])
        .unwrap();
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"v"},"view":{"query":"SELECT n FROM `p.d.t`"}}),
        )
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (name, expected) in [("t", Some("2")), ("v", None)] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/bigquery/v2/projects/p/datasets/d/tables/{name}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(response.status().is_success());
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(value["numRows"].as_str(), expected);
    }
}
