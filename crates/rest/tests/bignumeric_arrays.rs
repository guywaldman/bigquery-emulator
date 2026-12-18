use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn bignumeric_array_literals_and_struct_casts_preserve_precision() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT ARRAY<BIGNUMERIC>[0,1.00000000000000000000000000000000000001,-1e-38] AS v, (CAST(STRUCT(42 AS a) AS STRUCT<b BIGNUMERIC>)).b AS b";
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
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":[{"v":"0"},{"v":"1.00000000000000000000000000000000000001"},{"v":"-0.00000000000000000000000000000000000001"}]},{"v":"42"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["schema"]["fields"][1]["type"], "BIGNUMERIC");
}
