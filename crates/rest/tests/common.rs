use axum::{
    Router,
    body::Body,
    http::{Request, Response},
};
use serde_json::Value;
use tower::ServiceExt;

pub fn router(root: &std::path::Path) -> Router {
    bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.to_owned(), None),
    )
}

pub async fn query(app: Router, body: Value) -> Response<Body> {
    app.oneshot(
        Request::post("/bigquery/v2/projects/p/queries")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
    .unwrap()
}

pub async fn query_json(app: Router, body: Value) -> (axum::http::StatusCode, Value) {
    let response = query(app, body).await;
    let status = response.status();
    let body = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 1_000_000)
            .await
            .unwrap(),
    )
    .unwrap();
    (status, body)
}

pub async fn query_sql(app: &Router, sql: &str) -> (axum::http::StatusCode, Value) {
    query_json(
        app.clone(),
        serde_json::json!({"query":sql,"useLegacySql":false}),
    )
    .await
}
