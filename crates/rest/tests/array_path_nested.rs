use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn nested_array_path_keeps_integer_schema_and_order() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT v FROM UNNEST([STRUCT([STRUCT(STRUCT([STRUCT(5 AS zz)] AS z) AS y)] AS x), STRUCT([STRUCT(CAST(NULL AS STRUCT<z ARRAY<STRUCT<zz INT64>>>))]), STRUCT([STRUCT(STRUCT([STRUCT(6)]))])].x.y.z.zz) v ORDER BY v";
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
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"], json!([{"f":[{"v":"5"}]},{"f":[{"v":"6"}]}]));
}
