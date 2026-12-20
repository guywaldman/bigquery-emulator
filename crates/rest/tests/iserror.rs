use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn error_checks_handle_null_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT ISERROR(NULL) a, ISERROR(1/0) b, IFERROR(CAST(NULL AS INT64),42) c, IFERROR(1/0,42) d, NULLIFERROR(1/0) e";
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
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"false"},{"v":"true"},{"v":null},{"v":"42.0"},{"v":null}])
    );
}

#[tokio::test]
async fn iferror_in_having_uses_grouped_columns() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT MAX(b) AS v FROM (SELECT 0 AS a, 0 AS b UNION ALL SELECT 1, 10 UNION ALL SELECT 2, 20) GROUP BY a HAVING IFERROR(a + 1/a, 0) >= 0 ORDER BY v";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":query}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"0"}]},{"f":[{"v":"10"}]},{"f":[{"v":"20"}]}])
    );
}

#[tokio::test]
async fn handlers_catch_scalar_subquery_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT ISERROR((SELECT 1/0 AS v)) a, IFERROR((SELECT 1/0), 42) b, NULLIFERROR((SELECT 1/0)) c, ISERROR((SELECT NULL)) d";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":query}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"true"},{"v":"42.0"},{"v":null},{"v":"false"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "BOOLEAN");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
}

#[tokio::test]
async fn error_checks_in_having_keep_group_scope() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT MAX(b) AS v FROM UNNEST([STRUCT(0 AS a, 0 AS b), STRUCT(1, 10), STRUCT(2, 20)]) GROUP BY a HAVING ISERROR(a + 1/a) AND NULLIFERROR(a + 1/a) IS NULL";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":query}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"], json!([{"f":[{"v":"0"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}
