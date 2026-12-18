use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn nested_struct_paths_preserve_values_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (query, expected, ok) in [
        (
            "SELECT FLATTEN([STRUCT([STRUCT(5 AS y)] AS x), STRUCT(CAST(NULL AS ARRAY<STRUCT<y INT64>>)), STRUCT([STRUCT(6)])].x.y) AS v",
            json!([{"v":"5"},{"v":"6"}]),
            true,
        ),
        ("SELECT FLATTEN([1,2].x) AS v", json!(null), false),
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
        if ok {
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["rows"][0]["f"][0]["v"], expected);
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
        } else {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        }
    }
}
