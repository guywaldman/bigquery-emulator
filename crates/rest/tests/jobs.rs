use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(app: &axum::Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn dry_run_and_failed_load_preserve_table() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let base = "/bigquery/v2/projects/p";
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{base}/datasets"),
            json!({"datasetReference":{"datasetId":"d"}})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(call(&app,"POST",&format!("{base}/datasets/d/tables"),json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).await.0,StatusCode::OK);
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{base}/datasets/d/tables/t/insertAll"),
            json!({"rows":[{"json":{"n":5}}]})
        )
        .await
        .0,
        StatusCode::OK
    );
    let job =
        json!({"configuration":{"dryRun":true,"query":{"query":"SELECT 1; DELETE FROM `p.d.t`"}}});
    let (_, result) = call(&app, "POST", &format!("{base}/jobs"), job).await;
    assert!(result["status"]["errorResult"].is_object());
    let (_, data) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/t/data"),
        Value::Null,
    )
    .await;
    assert_eq!(data["rows"][0]["f"][0]["v"], "5");
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    std::fs::write(root.path().join("bucket/bad.json"), "{\"n\":\"bad\"}\n").unwrap();
    let job = json!({"configuration":{"load":{"sourceUris":["gs://bucket/bad.json"],"sourceFormat":"NEWLINE_DELIMITED_JSON","destinationTable":{"projectId":"p","datasetId":"d","tableId":"t"},"writeDisposition":"WRITE_TRUNCATE"}}});
    let (_, result) = call(&app, "POST", &format!("{base}/jobs"), job).await;
    assert!(result["status"]["errorResult"].is_object());
    let (_, data) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/t/data"),
        Value::Null,
    )
    .await;
    assert_eq!(data["rows"][0]["f"][0]["v"], "5");
}

#[tokio::test]
async fn copy_rejects_different_field_order() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    for (name, fields) in [
        (
            "source",
            json!([{"name":"a","type":"STRING"},{"name":"b","type":"STRING"}]),
        ),
        (
            "dest",
            json!([{"name":"b","type":"STRING"},{"name":"a","type":"STRING"}]),
        ),
    ] {
        assert_eq!(
            call(
                &app,
                "POST",
                &format!("{base}/datasets/d/tables"),
                json!({"tableReference":{"tableId":name},"schema":{"fields":fields}})
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    call(
        &app,
        "POST",
        &format!("{base}/datasets/d/tables/dest/insertAll"),
        json!({"rows":[{"json":{"a":"keep","b":"safe"}}]}),
    )
    .await;
    let (_,job)=call(&app,"POST",&format!("{base}/jobs"),json!({"configuration":{"copy":{"sourceTable":{"datasetId":"d","tableId":"source"},"destinationTable":{"datasetId":"d","tableId":"dest"},"writeDisposition":"WRITE_TRUNCATE"}}})).await;
    assert!(job["status"]["errorResult"].is_object());
    let (_, data) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/dest/data"),
        Value::Null,
    )
    .await;
    assert_eq!(data["rows"][0]["f"][0]["v"], "safe");
    assert_eq!(data["rows"][0]["f"][1]["v"], "keep");
}

#[tokio::test]
async fn dml_reports_affected_rows() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    call(&app,"POST",&format!("{base}/datasets/d/tables"),json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).await;
    let (_, job) = call(
        &app,
        "POST",
        &format!("{base}/jobs"),
        json!({"configuration":{"query":{"query":"INSERT INTO `p.d.t` VALUES (1), (2)"}}}),
    )
    .await;
    assert_eq!(job["statistics"]["query"]["statementType"], "INSERT");
    assert_eq!(job["statistics"]["query"]["numDmlAffectedRows"], "2");
}

#[tokio::test]
async fn rejects_malformed_and_nonquery_dry_run() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let path = "/bigquery/v2/projects/p/jobs";
    assert_eq!(
        call(
            &app,
            "POST",
            path,
            json!({"configuration":{"load":"invalid"}})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &app,
            "POST",
            path,
            json!({"configuration":{"dryRun":true,"copy":{}}})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn dataset_table_insert_and_query() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let base = "/bigquery/v2/projects/p/datasets";
    assert_eq!(
        call(
            &app,
            "POST",
            base,
            json!({"datasetReference":{"datasetId":"d"}})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(call(&app, "POST", &format!("{base}/d/tables"), json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).await.0, StatusCode::OK);
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{base}/d/tables/t/insertAll"),
            json!({"rows":[{"json":{"n":42}}]})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, result) = call(&app, "GET", &format!("{base}/d/tables/t/data"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["rows"][0]["f"][0]["v"], "42");
    let insert = format!("{base}/d/tables/t/insertAll");
    let mut body = json!({"rows":[{"json":{"n":43,"other":true}}, {"json":{"n":"bad"}}],
                          "ignoreUnknownValues":true});
    let (_, rejected) = call(&app, "POST", &insert, body.clone()).await;
    assert_eq!(rejected["insertErrors"].as_array().unwrap().len(), 2);
    body["skipInvalidRows"] = json!(true);
    let (_, partial) = call(&app, "POST", &insert, body).await;
    assert_eq!(partial["insertErrors"].as_array().unwrap().len(), 1);
    assert_eq!(partial["insertErrors"][0]["index"], 1);
    let (_, page) = call(
        &app,
        "GET",
        &format!("{base}/d/tables/t/data?maxResults=1&startIndex=1"),
        Value::Null,
    )
    .await;
    assert_eq!(page["totalRows"], "2");
    assert_eq!(page["rows"], json!([{"f":[{"v":"43"}]}]));
    let (status, first) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT 1 AS n UNION ALL SELECT 2 AS n", "maxResults":1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["rows"].as_array().unwrap().len(), 1);
    let id = first["jobReference"]["jobId"].as_str().unwrap();
    let token = first["pageToken"].as_str().unwrap();
    let (_, second) = call(
        &app,
        "GET",
        &format!("/bigquery/v2/projects/p/queries/{id}?maxResults=1&pageToken={token}"),
        Value::Null,
    )
    .await;
    assert_eq!(second["rows"][0]["f"][0]["v"], "2");
    let job = json!({"jobReference":{"jobId":"one"}, "configuration":{"query":{"query":"SELECT 42 AS n"}}});
    assert_eq!(
        call(&app, "POST", "/bigquery/v2/projects/p/jobs", job.clone())
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, "POST", "/bigquery/v2/projects/p/jobs", job)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (status, result) = call(&app, "GET", &format!("{base}/missing"), Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(result["error"]["errors"][0]["reason"], "notFound");
}
