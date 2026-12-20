use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn buckets_and_range_intersections_preserve_values_and_types() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT DATE_BUCKET(DATE '1950-01-04', INTERVAL 2 DAY) AS a, DATE_BUCKET(DATE '1949-12-31', INTERVAL 2 DAY) AS b, FORMAT_DATETIME('%H:%M:%S', DATETIME_BUCKET(DATETIME '2024-01-01 12:37:42', INTERVAL 15 MINUTE)) AS c, UNIX_SECONDS(TIMESTAMP_BUCKET(TIMESTAMP '1969-12-31 23:59:59+00', INTERVAL 30 SECOND, TIMESTAMP '1970-01-01 00:00:00+00')) AS d, RANGE_START(RANGE_INTERSECT(RANGE<DATE> '[2024-01-01, 2024-03-01)', RANGE<DATE> '[2024-02-01, UNBOUNDED)')) AS e";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1950-01-03"},{"v":"1949-12-30"},{"v":"12:30:00"},{"v":"-30"},{"v":"2024-02-01"}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["DATE", "DATE", "STRING", "INTEGER", "DATE"]);
}

#[tokio::test]
async fn justify_intervals_preserves_type_and_null() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT JUSTIFY_HOURS(INTERVAL 47 HOUR) AS h, JUSTIFY_DAYS(INTERVAL 370 DAY) AS d, JUSTIFY_INTERVAL(INTERVAL 720 HOUR) AS i, JUSTIFY_INTERVAL(CAST(NULL AS INTERVAL)) AS n";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"0-0 1 23:0:0"},{"v":"1-0 10 0:0:0"},{"v":"0-1 0 0:0:0"},{"v":null}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["type"] == "INTERVAL")
    );
}

#[tokio::test]
async fn sessionize_returns_original_rows_and_range_type() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "WITH t AS (SELECT 1 AS id, RANGE<DATE> '[2024-01-01, 2024-01-03)' AS r UNION ALL SELECT 2, RANGE<DATE> '[2024-01-03, 2024-01-05)') SELECT id, session_range FROM RANGE_SESSIONIZE(TABLE t, 'r', []) ORDER BY id";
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
    assert_eq!(body["schema"]["fields"][1]["type"], "RANGE");
    assert_eq!(body["rows"].as_array().unwrap().len(), 2);
    assert_eq!(body["rows"][0]["f"][0]["v"], "1");
    assert_eq!(body["rows"][1]["f"][0]["v"], "2");
    assert_eq!(body["rows"][0]["f"][1]["v"], body["rows"][1]["f"][1]["v"]);
}

#[tokio::test]
async fn month_bucket_keeps_custom_origin() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT DATE_BUCKET(DATE '2026-11-23', INTERVAL 1 MONTH, DATE '2026-01-15') AS d, DATETIME_BUCKET(DATETIME '2024-03-15 11:59:59', INTERVAL 1 MONTH, DATETIME '2024-01-15 12:00:00') AS dt";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"2026-11-15"},{"v":"2024-02-15T12:00:00"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "DATE");
    assert_eq!(body["schema"]["fields"][1]["type"], "DATETIME");
}

#[tokio::test]
async fn gap_fill_values_types_and_partition() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "WITH t AS (SELECT DATETIME '2024-01-01 00:00:00' AS ts, 'a' AS p, 10 AS v, 'x' AS s UNION ALL SELECT DATETIME '2024-01-01 00:02:00','a',20,'y') SELECT * FROM GAP_FILL(TABLE t, ts_column=>'ts', bucket_width=>INTERVAL 1 MINUTE, partitioning_columns=>['p'], value_columns=>[('v','linear'),('s','locf')]) ORDER BY ts";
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
    assert_eq!(
        body["rows"][1]["f"],
        json!([{"v":"2024-01-01T00:01:00"},{"v":"a"},{"v":"15"},{"v":"x"}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["DATETIME", "STRING", "INTEGER", "STRING"]);
}

#[tokio::test]
async fn parsing_defaults_and_time_diff_boundaries() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT PARSE_DATE('%m-%d', '02-15') AS d, UNIX_MICROS(PARSE_TIMESTAMP('%Y-%m-%d %H:%M:%E6S', '1970-01-01 00:00:00.123456')) AS us, TIME_DIFF(TIME '01:00:00', TIME '00:59:59.999999', HOUR) AS f, TIME_DIFF(TIME '00:59:59.999999', TIME '01:00:00', HOUR) AS r";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1970-02-15"},{"v":"123456"},{"v":"1"},{"v":"-1"}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["DATE", "INTEGER", "INTEGER", "INTEGER"]);
}

#[tokio::test]
async fn format_arrays_and_null_elements() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT FORMAT('%t', [1, NULL, 3]) AS a, FORMAT('%T', ['a', NULL, 'b']) AS b, FORMAT('%t', CAST(NULL AS ARRAY<INT64>)) AS n";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"[1, NULL, 3]"},{"v":"[\"a\", NULL, \"b\"]"},{"v":"NULL"}])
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
async fn correlated_array_and_scalar_subqueries() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT x, y, (SELECT (SELECT x + z) FROM UNNEST([10]) z) AS v FROM UNNEST([1,2,3]) x, UNNEST(ARRAY(SELECT a FROM UNNEST([x,x+10]) a WHERE x<3 ORDER BY a)) y ORDER BY x,y";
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
    assert_eq!(
        body["rows"],
        json!([{ "f":[{"v":"1"},{"v":"1"},{"v":"11"}]},{"f":[{"v":"1"},{"v":"11"},{"v":"11"}]},{"f":[{"v":"2"},{"v":"2"},{"v":"12"}]},{"f":[{"v":"2"},{"v":"12"},{"v":"12"}]}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "INTEGER")
    );
}

#[tokio::test]
async fn cast_interval_strings_and_invalid_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT SAFE_CAST('1-2' AS INTERVAL) AS a, SAFE_CAST('PT1H2M' AS INTERVAL) AS b, SAFE_CAST('1' AS INTERVAL) AS c, SAFE_CAST('P1' AS INTERVAL) AS d";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1-2 0 0:0:0"},{"v":"0-0 0 1:2:0"},{"v":null},{"v":null}])
    );
    for field in body["schema"]["fields"].as_array().unwrap() {
        assert_eq!(field["type"], "INTERVAL");
    }
}

#[tokio::test]
async fn bucket_null_arguments_preserve_logical_types() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT DATE_BUCKET('2020-02-15', NULL) AS d, DATETIME_BUCKET(NULL, NULL) AS dt, TIMESTAMP_BUCKET(NULL, NULL) AS ts, DATE_BUCKET('1950-01-04', INTERVAL 2 DAY) AS v";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":null},{"v":null},{"v":null},{"v":"1950-01-03"}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["DATE", "DATETIME", "TIMESTAMP", "DATE"]);
}

#[tokio::test]
async fn null_range_endpoints_preserve_types() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT RANGE_START(CAST(NULL AS RANGE<DATE>)) AS d, RANGE_END(CAST(NULL AS RANGE<DATETIME>)) AS dt, RANGE_START(CAST(NULL AS RANGE<TIMESTAMP>)) AS ts";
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
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":null},{"v":null},{"v":null}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["DATE", "DATETIME", "TIMESTAMP"]);
}
