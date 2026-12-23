use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn materialized_view_rest_lifecycle() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let base = "/bigquery/v2/projects/p/datasets/d/tables";
    let response = app.clone().oneshot(Request::builder().method(Method::POST).uri(base).header("content-type", "application/json").body(Body::from(json!({"tableReference":{"tableId":"v"},"materializedView":{"query":"SELECT 42 AS n"}}).to_string())).unwrap()).await.unwrap();
    assert!(response.status().is_success());
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("{base}/v"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let value: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(value["type"], "MATERIALIZED_VIEW");
    assert_eq!(value["materializedView"]["query"], "SELECT 42 AS n");
    assert_eq!(value["schema"]["fields"][0]["type"], "INTEGER");
    let response = app
        .clone()
        .oneshot(Request::builder().uri(base).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let list: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(list["tables"][0]["type"], "MATERIALIZED_VIEW");
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("{base}/v"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("{base}/v"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn refresh_and_base_changes_remain_visible_over_rest() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for sql in [
        "CREATE SCHEMA `p.d`",
        "CREATE TABLE `p.d.t` (n INT64)",
        "INSERT INTO `p.d.t` VALUES (1)",
        "CREATE MATERIALIZED VIEW `p.d.v` OPTIONS(enable_refresh=false,refresh_interval_minutes=5) AS SELECT n FROM `p.d.t`",
        "CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.v')",
        "INSERT INTO `p.d.t` VALUES (2)",
    ] {
        let (status, result) = super::common::query_sql(&app, sql).await;
        assert!(status.is_success(), "{sql}: {result}");
    }
    let (status, result) = super::common::query_sql(&app, "SELECT n FROM `p.d.v` ORDER BY n").await;
    assert!(status.is_success(), "{result}");
    assert_eq!(result["rows"], json!([{"f":[{"v":"1"}]},{"f":[{"v":"2"}]}]));
    let response = app
        .oneshot(
            Request::builder()
                .uri("/bigquery/v2/projects/p/datasets/d/tables/v")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let metadata: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(metadata["materializedView"]["enableRefresh"], false);
    assert_eq!(metadata["materializedView"]["refreshIntervalMs"], "300000");
    assert!(metadata["materializedView"]["lastRefreshTime"].is_string());
}

#[tokio::test]
async fn refresh_preserves_numeric_float_date_and_timestamp() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for sql in [
        "CREATE SCHEMA `p.d`",
        "CREATE TABLE `p.d.t` AS SELECT NUMERIC '9007199254740993.123456789' AS n, CAST('NaN' AS FLOAT64) AS f, DATE '9999-12-31' AS d, TIMESTAMP '9999-12-31 23:59:59.999999+00' AS ts UNION ALL SELECT NUMERIC '0.000000001', -0.0, DATE '0001-01-01', TIMESTAMP '1969-12-31 23:59:59.999999+00'",
        "CREATE MATERIALIZED VIEW `p.d.v` OPTIONS(enable_refresh=false) AS SELECT n,f,d,ts FROM `p.d.t`",
        "CREATE MATERIALIZED VIEW `p.d.s` OPTIONS(enable_refresh=false) AS SELECT SUM(n) AS n FROM `p.d.t`",
    ] {
        let (status, result) = super::common::query_sql(&app, sql).await;
        assert!(status.is_success(), "{sql}: {result}");
    }
    let sql = "SELECT n,f,d,UNIX_MICROS(ts) AS us FROM `p.d.v` ORDER BY us";
    let (status, live) = super::common::query_sql(&app, sql).await;
    assert!(status.is_success(), "{live}");
    for view in ["v", "s"] {
        let (status, result) = super::common::query_sql(
            &app,
            &format!("CALL BQ.REFRESH_MATERIALIZED_VIEW('p.d.{view}')"),
        )
        .await;
        assert!(status.is_success(), "{result}");
    }
    let (status, reused) = super::common::query_sql(&app, sql).await;
    assert!(status.is_success(), "{reused}");
    assert_eq!(reused["schema"], live["schema"]);
    assert_eq!(reused["rows"], live["rows"]);
    assert_eq!(reused["rows"][1]["f"][3]["v"], "253402300799999999");
    let (status, sum) = super::common::query_sql(&app, "SELECT n FROM `p.d.s`").await;
    assert!(status.is_success(), "{sum}");
    assert_eq!(sum["schema"]["fields"][0]["type"], "NUMERIC");
    assert_eq!(sum["rows"][0]["f"][0]["v"], "9007199254740993.123456790");
}
