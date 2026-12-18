use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn flatten_preserves_json_type_values_and_empty_results() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (query, rows) in [
        (
            r#"SELECT JSON_FLATTEN(JSON '[[1,null],{"a":[2]}]') AS v"#,
            Some(json!([{"v":"1"},{"v":"null"},{"v":"{\"a\":[2]}"}])),
        ),
        ("SELECT JSON_FLATTEN(JSON '[1]') AS v WHERE FALSE", None),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":query,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        if let Some(expected) = rows {
            assert_eq!(body["rows"][0]["f"][0]["v"], expected);
        }
        assert_eq!(body["schema"]["fields"][0]["type"], "JSON");
        assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    }
}
