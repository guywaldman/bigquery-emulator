use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn sql_external_table_lifecycle() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    let path = root.path().join("bucket/data.csv");
    std::fs::write(&path, "n,name\n1,one\n").unwrap();
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        e,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let create = "CREATE EXTERNAL TABLE `p.d.ext` (n INT64, name STRING) OPTIONS(format='CSV', uris=['gs://bucket/data.csv'], skip_leading_rows=1)";
    let (status, body) = super::common::query_sql(&app, create).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let response = app
        .clone()
        .oneshot(
            Request::get("/bigquery/v2/projects/p/datasets/d/tables/ext")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let metadata: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(metadata["type"], "EXTERNAL");
    assert_eq!(
        metadata["externalDataConfiguration"]["csvOptions"]["skipLeadingRows"],
        1
    );
    for (data, expected) in [("n,name\n1,one\n", "1"), ("n,name\n2,two\n", "2")] {
        std::fs::write(&path, data).unwrap();
        let (status, body) = super::common::query_sql(&app, "SELECT n,name FROM `p.d.ext`").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"][0]["f"][0]["v"], expected);
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    }
    let (status, _) = super::common::query_sql(&app, "CREATE EXTERNAL TABLE IF NOT EXISTS `p.d.ext` (n INT64) OPTIONS(format='CSV', uris=['gs://bucket/data.csv'])").await;
    assert_eq!(status, StatusCode::OK);
    std::fs::write(root.path().join("bucket/data.json"), "{\"n\":3}\n").unwrap();
    let replace = "CREATE OR REPLACE EXTERNAL TABLE `p.d.ext` (n INT64) OPTIONS(format='JSON', uris=['gs://bucket/data.json'])";
    let (status, body) = super::common::query_sql(&app, replace).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = super::common::query_sql(&app, "SELECT n FROM `p.d.ext`").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "3");
    for invalid in [
        "CREATE OR REPLACE EXTERNAL TABLE `p.d.ext` (n INT64) OPTIONS(format='CSV', uris=['file:///etc/passwd'])",
        "CREATE OR REPLACE EXTERNAL TABLE `p.d.ext` (n INT64) OPTIONS(format='CSV', uris=['gs://bucket/../data.csv'])",
        "CREATE OR REPLACE EXTERNAL TABLE `p.d.ext` (n INT64) OPTIONS(format='CSV', uris=['gs://bucket/data.csv'], unknown_option=TRUE)",
        "CREATE EXTERNAL TABLE `p.d.bad` (n INT64) OPTIONS(format='CSV', uris=['gs://bucket/data.csv'",
        "CREATE EXTERNAL TABLE `p.d.bad` OPTIONS(format='CSV', uris=['gs://bucket/data.csv'])",
        "DROP TABLE `p.d.ext`",
    ] {
        let (status, _) = super::common::query_sql(&app, invalid).await;
        assert_ne!(status, StatusCode::OK, "{invalid}");
    }
    let (status, body) = super::common::query_sql(&app, "SELECT n FROM `p.d.ext`").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "3");
    let (status, body) =
        super::common::query_sql(&app, "CREATE TABLE `p.d.regular` AS SELECT 42 AS n").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = super::common::query_sql(&app, "CREATE OR REPLACE EXTERNAL TABLE `p.d.regular` (n INT64) OPTIONS(format='JSON', uris=['gs://bucket/data.json'])").await;
    assert_ne!(status, StatusCode::OK);
    let (status, body) = super::common::query_sql(&app, "SELECT n FROM `p.d.regular`").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"][0]["f"][0]["v"], "42");
    let (status, body) = super::common::query_sql(&app, "DROP EXTERNAL TABLE `p.d.ext`").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = super::common::query_sql(&app, "SELECT n FROM `p.d.ext`").await;
    assert_ne!(status, StatusCode::OK);
    assert!(root.path().join("bucket/data.json").exists());
    let (status, _) =
        super::common::query_sql(&app, "DROP EXTERNAL TABLE IF EXISTS `p.d.ext`").await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn sql_external_table_nested_json_schema() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    std::fs::write(
        root.path().join("bucket/data.json"),
        "{\"item\":{\"v\":7},\"values\":[1,2]}\n",
    )
    .unwrap();
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        e,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "CREATE EXTERNAL TABLE `p.d.ext` (item STRUCT<v INT64>, values ARRAY<INT64>) OPTIONS(format='NEWLINE_DELIMITED_JSON', uris=['gs://bucket/data.json'])";
    let (status, body) = super::common::query_sql(&app, sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let response = app
        .clone()
        .oneshot(
            Request::get("/bigquery/v2/projects/p/datasets/d/tables/ext")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let metadata: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(metadata["schema"]["fields"][0]["type"], "RECORD");
    assert_eq!(
        metadata["schema"]["fields"][0]["fields"][0]["type"],
        "INTEGER"
    );
    assert_eq!(metadata["schema"]["fields"][1]["mode"], "REPEATED");
    let (status, body) = super::common::query_sql(
        &app,
        "SELECT item.v AS v, ARRAY_LENGTH(values) AS n FROM `p.d.ext`",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"7"},{"v":"2"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}
