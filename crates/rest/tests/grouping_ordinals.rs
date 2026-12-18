use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn grouping_flags_and_ordinal_sets_preserve_nulls() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT a, GROUPING(a)-1 AS g FROM (SELECT 1 AS a UNION ALL SELECT NULL) GROUP BY GROUPING SETS(1,()) HAVING GROUPING(a)=0 ORDER BY a";
    let response = app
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":"-1"}]},{"f":[{"v":"1"},{"v":"-1"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}
