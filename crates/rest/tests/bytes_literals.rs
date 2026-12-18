use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn bytes_escapes_and_utf8_casts() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = r#"SELECT b'\1234' AS b, CAST(b'\xe2\x82\xac' AS STRING) AS s, SAFE_CAST(b'\xff' AS STRING) AS n, LENGTH(CAST('\xEE' AS BYTES)) AS l, UPPER(b'aB\xff') AS u, b'Ab' = b'ab' AS eq, SPLIT(b'', b'') AS pieces"#;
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
        json!([{"v":"UzQ="},{"v":"€"},{"v":null},{"v":"2"},{"v":"QUL/"},{"v":"false"},{"v":[{"v":""}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "BYTES");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
}
