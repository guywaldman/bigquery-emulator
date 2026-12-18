use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn strict_string_casts() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, expected) in [
        (
            "SELECT SAFE_CAST('1.5' AS INT64) AS i,SAFE_CAST('yes' AS BOOL) AS b,CAST('TrUe' AS BOOL) AS t",
            StatusCode::OK,
        ),
        ("SELECT CAST('1e3' AS INT64)", StatusCode::BAD_REQUEST),
        ("SELECT CAST('1' AS BOOL)", StatusCode::BAD_REQUEST),
    ] {
        let response = app
            .clone()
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
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(status, expected, "{sql}: {body}");
        if status == StatusCode::OK {
            assert_eq!(
                body["rows"],
                json!([{"f":[{"v":null},{"v":null},{"v":"true"}]}])
            );
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["schema"]["fields"][1]["type"], "BOOLEAN");
        }
    }
}

#[tokio::test]
async fn timestamp_precision_is_checked() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, status) in [
        (
            "SELECT CAST('2024-01-01 00:00:00.1234567+00' AS TIMESTAMP) AS v",
            StatusCode::BAD_REQUEST,
        ),
        (
            "SELECT SAFE_CAST('2024-01-01 00:00:00.1234567+00' AS TIMESTAMP) AS v",
            StatusCode::OK,
        ),
    ] {
        let response = app
            .clone()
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
        let actual = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(actual, status, "{body}");
        if status == StatusCode::OK {
            assert_eq!(body["rows"], json!([{"f":[{"v":null}]}]));
            assert_eq!(body["schema"]["fields"][0]["type"], "TIMESTAMP");
        }
    }
}

#[tokio::test]
async fn cast_overflow_reports_the_value() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type", "application/json").body(Body::from(json!({"query":"SELECT CAST(9223372036854775808 AS INT64)", "useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body["error"]["message"],
        "INT64 cast out of range: 9223372036854775808"
    );
}
