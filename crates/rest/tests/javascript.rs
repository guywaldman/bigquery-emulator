#![cfg(feature = "js")]
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(app: &axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    (status, value)
}

#[tokio::test]
async fn imported_javascript_routine_is_bounded_and_recoverable() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    std::fs::write(
        root.path().join("bucket/lib.js"),
        "function maximum(a){return Math.max(...a)}",
    )
    .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let path = "/bigquery/v2/projects/p/datasets/d/routines";
    let mut routine = json!({"routineReference":{"routineId":"jsmax"}, "routineType":"SCALAR_FUNCTION", "language":"JAVASCRIPT", "arguments":[{"name":"a","dataType":{"typeKind":"ARRAY","arrayElementType":{"typeKind":"FLOAT64"}}}], "returnType":{"typeKind":"FLOAT64"}, "definitionBody":"return maximum(a)", "importedLibraries":["gs://bucket/lib.js"]});
    routine["importedLibraries"] = json!(["gs://bucket/../lib.js"]);
    assert_eq!(
        call(&app, path, routine.clone()).await.0,
        StatusCode::BAD_REQUEST
    );
    routine["importedLibraries"] = json!(["gs://bucket/lib.js"]);
    assert_eq!(call(&app, path, routine.clone()).await.0, StatusCode::OK);
    let (status, response) = call(
        &app,
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT d.jsmax([1.0,3.0,2.0]) AS result"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["schema"]["fields"][0]["type"], "FLOAT");
    assert_eq!(response["rows"][0]["f"][0]["v"], "3.0");
    routine["routineReference"]["routineId"] = json!("looping");
    routine["definitionBody"] = json!("while (true) {}");
    routine["importedLibraries"] = json!([]);
    assert_eq!(call(&app, path, routine).await.0, StatusCode::OK);
    let start = std::time::Instant::now();
    let (status, _) = call(
        &app,
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT d.looping([1.0])", "jobTimeoutMs":10}),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
    assert!(start.elapsed() < std::time::Duration::from_secs(3));
    let (status, response) = call(
        &app,
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT 42 AS result"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["rows"][0]["f"][0]["v"], "42");
}
