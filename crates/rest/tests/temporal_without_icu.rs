use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn timestamp_operations_return_values_and_types() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT EXTRACT(MONTH FROM TIMESTAMP '2024-03-01 00:30:00+00') AS utc_month, EXTRACT(MONTH FROM TIMESTAMP '2024-03-01 00:30:00+00' AT TIME ZONE 'America/Los_Angeles') AS local_month, DATETIME_DIFF(TIMESTAMP '2024-01-02 00:00:00+00', TIMESTAMP '2024-01-01 23:00:00+00', DAY) AS elapsed, INTERVAL 1 SECOND + TIMESTAMP '1999-12-31 23:59:59.123456+00' AS added";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"3"},{"v":"2"},{"v":"0"},{"v":"946684800.123456000"}])
    );
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["INTEGER", "INTEGER", "INTEGER", "TIMESTAMP"]
    );
}

#[tokio::test]
async fn date_add_and_datetime_add_preserve_input_types() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT DATE_SUB(DATE '2000-03-31', INTERVAL 1 MONTH) AS d, DATE_ADD(DATETIME '2000-01-01 12:34:56.123456', INTERVAL 1 HOUR) AS dt, DATETIME_ADD(TIMESTAMP '2000-01-01 00:00:00+00', INTERVAL 1 SECOND) AS ts";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query": sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"2000-02-29"},{"v":"2000-01-01T13:34:56.123456"},{"v":"946684801.000000000"}])
    );
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["DATE", "DATETIME", "TIMESTAMP"]
    );
}

#[tokio::test]
async fn timestamp_range_bounds_use_query_time_zone() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries")
        .header("content-type", "application/json")
        .body(Body::from(json!({"query":"SELECT RANGE<TIMESTAMP> '[2020-01-01, 2020-01-02)' AS r", "connectionProperties":[{"key":"time_zone","value":"America/Los_Angeles"}]}).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        "[1577865600.000000, 1577952000.000000)"
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "RANGE");
    assert_eq!(
        body["schema"]["fields"][0]["rangeElementType"]["type"],
        "TIMESTAMP"
    );
}

#[tokio::test]
async fn date_trunc_keeps_datetime_type() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":"SELECT DATE_TRUNC(DATETIME '2024-02-29 12:34:56', HOUR) AS v"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "2024-02-29T12:00:00");
    assert_eq!(body["schema"]["fields"][0]["type"], "DATETIME");
}

#[tokio::test]
async fn datetime_cast_accepts_lowercase_t_separator() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":"SELECT CAST('2016-11-06t00:30:41.123456' AS DATETIME) AS v"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "2016-11-06T00:30:41.123456");
    assert_eq!(body["schema"]["fields"][0]["type"], "DATETIME");
}

#[tokio::test]
async fn civil_leap_seconds_and_safe_casts() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries")
        .header("content-type", "application/json")
        .body(Body::from(json!({"query":"SELECT TIME '23:59:60.123456' AS t, DATETIME '2015-11-06 23:59:60.5' AS d, SAFE_CAST('12:59:60.1234567' AS TIME) AS invalid"}).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"00:00:00"},{"v":"2015-11-07T00:00:00"},{"v":null}])
    );
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["TIME", "DATETIME", "TIME"]
    );
}

#[tokio::test]
async fn civil_cast_to_string_pads_fraction() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT CAST(TIME '01:02:03.12' AS STRING) AS t, CAST(DATETIME '2006-01-02 01:02:03.12345' AS STRING) AS d";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"01:02:03.120"},{"v":"2006-01-02 01:02:03.123450"}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "STRING")
    );
}

#[tokio::test]
async fn string_timestamp_uses_requested_zone() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries")
        .header("content-type", "application/json")
        .body(Body::from(json!({"query":"SELECT STRING(TIMESTAMP '2024-03-10 10:30:45+00', 'America/Los_Angeles') AS v"}).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "2024-03-10 03:30:45-07");
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
}

#[tokio::test]
async fn civil_format_includes_iso_year_and_zone() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT FORMAT_DATE('%j %g %%g', DATE '2021-01-01') AS iso, FORMAT_DATETIME('%D %T', TIMESTAMP '2001-02-03 12:05:06+00', 'America/New_York') AS local";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"001 20 %g"},{"v":"02/03/01 07:05:06"}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "STRING")
    );
}
