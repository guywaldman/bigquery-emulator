#![cfg(feature = "collation")]

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn collation_order_and_case_return_expected_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT x, RANK() OVER (ORDER BY x COLLATE 'en_US') AS r, CASE COLLATE(x,'und:ci') WHEN 'a' THEN 1 ELSE 0 END AS matches FROM UNNEST(['B','a','A']) x ORDER BY x COLLATE 'en_US'";
    let response = app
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
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["STRING", "INTEGER", "INTEGER"]
    );
    assert_eq!(
        body["rows"],
        json!([{ "f": [{"v":"a"},{"v":"1"},{"v":"1"}] },{ "f": [{"v":"A"},{"v":"2"},{"v":"1"}] },{ "f": [{"v":"B"},{"v":"3"},{"v":"0"}] }])
    );
}
