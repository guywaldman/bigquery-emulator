use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn strict_float64_from_json_reports_values_and_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (query, ok) in [
        (
            "SELECT FLOAT64(JSON '9.8') AS a, SAFE.FLOAT64(JSON '\"x\"') AS b, FLOAT64(JSON '9007199254740992', wide_number_mode => 'exact') AS c",
            true,
        ),
        (
            "SELECT FLOAT64(JSON '18446744073709551615', wide_number_mode => 'exact')",
            false,
        ),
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
            assert_eq!(
                body["rows"][0]["f"],
                json!([{"v":"9.8"},{"v":null},{"v":"9007199254740992.0"}])
            );
            assert!(
                body["schema"]["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|f| f["type"] == "FLOAT")
            );
        } else {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        }
    }
}
