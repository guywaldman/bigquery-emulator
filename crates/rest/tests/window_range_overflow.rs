use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn integer_range_frame_at_extremes() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT x, COUNT(*) OVER (ORDER BY x RANGE BETWEEN 2 PRECEDING AND 2 FOLLOWING) AS n FROM UNNEST([-9223372036854775808, -9223372036854775807, 9223372036854775807]) x ORDER BY x";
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    let counts: Vec<_> = body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["f"][1]["v"].as_str().unwrap())
        .collect();
    assert_eq!(counts, ["2", "2", "1"]);
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}
