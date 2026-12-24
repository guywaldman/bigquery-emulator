use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn unprefixed_rest_paths() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (prefix, other) in [("", "/bigquery/v2"), ("/bigquery/v2", "")] {
        let (status, response) = call(
            &app,
            "POST",
            &format!("{prefix}/projects/test-project/queries?prettyPrint=false"),
            json!({"query":"SELECT 42 AS n UNION ALL SELECT 43 ORDER BY n"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{prefix}: {response}");
        assert_eq!(response["jobReference"]["projectId"], "test-project");
        assert_eq!(response["rows"][0]["f"][0]["v"], "42");
        let job_id = response["jobReference"]["jobId"].as_str().unwrap();
        let (status, page) = call(
            &app,
            "GET",
            &format!("{other}/projects/test-project/queries/{job_id}?maxResults=1"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["rows"].as_array().unwrap().len(), 1);
        assert!(page["pageToken"].is_string());
    }
    for path in [
        "/$discovery/rest",
        "/bigquery/v2/$discovery/rest",
        "/discovery/v1/apis/bigquery/v2/rest",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get(path)
                    .header("host", "example.test")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn standalone_temporary_function_is_scoped_to_session() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    let (status, response) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"CREATE TEMP FUNCTION f(x INT64) AS (x+1)","createSession":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let job_id = response["jobReference"]["jobId"].as_str().unwrap();
    let (_, job) = call(&app, "GET", &format!("{base}/jobs/{job_id}"), Value::Null).await;
    let id = job["statistics"]["sessionInfo"]["sessionId"]
        .as_str()
        .unwrap();
    let (status, response) = call(&app, "POST", &format!("{base}/queries"), json!({"query":"SELECT f(41) AS n","connectionProperties":[{"key":"session_id","value":id}]})).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["rows"][0]["f"][0]["v"], "42");
    let (status, _) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT f(41)"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn query_jobs_reject_final_null_array_elements() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for sql in [
        "SELECT [1,NULL]",
        "DECLARE x ARRAY<INT64> DEFAULT [1,NULL]; SELECT x",
    ] {
        let (_, job) = call(
            &app,
            "POST",
            "/bigquery/v2/projects/p/jobs",
            json!({"configuration":{"query":{"query":sql}}}),
        )
        .await;
        assert_eq!(
            job["status"]["errorResult"]["message"], "Array cannot have a null element",
            "{job}"
        );
    }
}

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
async fn ingestion_partition_truncate_load_and_query() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    let (status, response) = call(&app, "POST", &format!("{base}/datasets/d/tables"), json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]},"timePartitioning":{"type":"DAY"}})).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    for (day, n) in [("20190809", 1), ("20190810", 2)] {
        std::fs::write(
            root.path().join("bucket/data.json"),
            format!("{{\"n\":{n}}}\n"),
        )
        .unwrap();
        let (_, job) = call(&app, "POST", &format!("{base}/jobs"), json!({"configuration":{"load":{"sourceUris":["gs://bucket/data.json"],"sourceFormat":"NEWLINE_DELIMITED_JSON","destinationTable":{"datasetId":"d","tableId":format!("t${day}")},"writeDisposition":"WRITE_APPEND"}}})).await;
        assert!(job["status"]["errorResult"].is_null(), "{job}");
    }
    let (_, job) = call(&app, "POST", &format!("{base}/jobs"), json!({"configuration":{"query":{"query":"SELECT 3 AS n","destinationTable":{"datasetId":"d","tableId":"t$20190809"},"writeDisposition":"WRITE_TRUNCATE"}}})).await;
    assert!(job["status"]["errorResult"].is_null(), "{job}");
    let (_, data) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/t/data"),
        Value::Null,
    )
    .await;
    let mut values: Vec<_> = data["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["f"][0]["v"].as_str().unwrap())
        .collect();
    values.sort();
    assert_eq!(values, ["2", "3"]);
}

#[tokio::test]
async fn external_table_reads_current_source() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    std::fs::write(root.path().join("bucket/data.json"), "{\"n\":1}\n").unwrap();
    let (status, response) = call(&app, "POST", &format!("{base}/datasets/d/tables"), json!({"tableReference":{"tableId":"ext"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]},"externalDataConfiguration":{"sourceFormat":"NEWLINE_DELIMITED_JSON","sourceUris":["gs://bucket/data.json"]}})).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    for n in [1, 2] {
        std::fs::write(
            root.path().join("bucket/data.json"),
            format!("{{\"n\":{n}}}\n"),
        )
        .unwrap();
        let (status, result) = call(
            &app,
            "POST",
            &format!("{base}/queries"),
            json!({"query":"SELECT n FROM `p.d.ext`"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["rows"][0]["f"][0]["v"], n.to_string(), "{result}");
        assert_eq!(result["schema"]["fields"][0]["type"], "INTEGER");
    }
    for query in [
        "SELECT e.n FROM `p.d.ext` AS e",
        "SELECT ext.n FROM `p.d.ext`",
        "WITH x AS (SELECT n FROM `p.d.ext`) SELECT n FROM x",
        "SELECT e.n FROM `p.d.ext` e JOIN `p.d.ext` f ON e.n=f.n",
        "SELECT e.n FROM `p.d.ext` e, `p.d.ext` f WHERE e.n=f.n",
        "SELECT * FROM `p.d.ext` WHERE EXISTS (WITH ext AS (SELECT 1) SELECT * FROM ext)",
    ] {
        let (status, result) = call(
            &app,
            "POST",
            &format!("{base}/queries"),
            json!({"query":query}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{query}: {result}");
        assert_eq!(result["rows"][0]["f"][0]["v"], "2", "{query}: {result}");
    }
    let (status, result) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT * FROM ext WHERE EXISTS (WITH ext AS (SELECT 1) SELECT * FROM ext)","defaultDataset":{"projectId":"p","datasetId":"d"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["rows"][0]["f"][0]["v"], "2", "{result}");
    for query in [
        "DELETE FROM `p.d.ext` WHERE TRUE",
        "UPDATE `p.d.ext` SET n = 99 WHERE TRUE",
        "INSERT INTO `p.d.ext` SELECT 99",
    ] {
        let (status, result) = call(
            &app,
            "POST",
            &format!("{base}/queries"),
            json!({"query":query}),
        )
        .await;
        assert_ne!(status, StatusCode::OK, "{query}: {result}");
        assert_eq!(
            std::fs::read_to_string(root.path().join("bucket/data.json")).unwrap(),
            "{\"n\":2}\n"
        );
    }
    std::fs::remove_file(root.path().join("bucket/data.json")).unwrap();
    let (status, result) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"WITH ext AS (SELECT 7 AS n) SELECT n FROM ext","defaultDataset":{"projectId":"p","datasetId":"d"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["rows"][0]["f"][0]["v"], "7", "{result}");
    let (status, _) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT n FROM `p.d.ext`"}),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
}

#[tokio::test]
async fn field_partition_copy_and_query_are_scoped() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    for table in ["src", "dst"] {
        let (status, result) = call(&app, "POST", &format!("{base}/datasets/d/tables"), json!({"tableReference":{"tableId":table},"schema":{"fields":[{"name":"day","type":"DATE"},{"name":"n","type":"INTEGER"}]},"timePartitioning":{"type":"DAY","field":"day"}})).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        for (day, n) in [("2024-01-01", 1), ("2024-01-02", 2)] {
            let n = if table == "src" { n + 10 } else { n };
            let (_, job) = call(&app, "POST", &format!("{base}/jobs"), json!({"configuration":{"query":{"query":format!("SELECT DATE '{day}' AS day, {n} AS n"),"destinationTable":{"datasetId":"d","tableId":table},"writeDisposition":"WRITE_APPEND"}}})).await;
            assert!(job["status"]["errorResult"].is_null(), "{job}");
        }
    }
    let (_, bad) = call(&app, "POST", &format!("{base}/jobs"), json!({"configuration":{"query":{"query":"SELECT DATE '2024-01-02' AS day, 9 AS n","destinationTable":{"datasetId":"d","tableId":"dst$20240101"},"writeDisposition":"WRITE_TRUNCATE"}}})).await;
    assert!(bad["status"]["errorResult"].is_object(), "{bad}");
    let (_, job) = call(&app, "POST", &format!("{base}/jobs"), json!({"configuration":{"copy":{"sourceTable":{"datasetId":"d","tableId":"src$20240101"},"destinationTable":{"datasetId":"d","tableId":"dst$20240101"},"writeDisposition":"WRITE_TRUNCATE"}}})).await;
    assert!(job["status"]["errorResult"].is_null(), "{job}");
    let (status, result) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT n FROM `p.d.dst` ORDER BY n"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["rows"],
        json!([{"f":[{"v":"2"}]},{"f":[{"v":"11"}]}])
    );
}

#[tokio::test]
async fn query_job_priority_defaults_to_interactive() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (_, response) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT 1"}),
    )
    .await;
    let id = response["jobReference"]["jobId"].as_str().unwrap();
    let (_, job) = call(
        &app,
        "GET",
        &format!("/bigquery/v2/projects/p/jobs/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(job["configuration"]["query"]["priority"], "INTERACTIVE");
    let (_, job) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/jobs",
        json!({"configuration":{"query":{"query":"SELECT 1"}}}),
    )
    .await;
    assert_eq!(job["configuration"]["query"]["priority"], "INTERACTIVE");
}

#[tokio::test]
async fn rejected_requests_have_api_error_envelopes() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (method, path, code, reason) in [
        (
            "GET",
            "/bigquery/v2/projects/p/unknown",
            StatusCode::NOT_FOUND,
            "notFound",
        ),
        (
            "PUT",
            "/bigquery/v2/projects/p/queries",
            StatusCode::METHOD_NOT_ALLOWED,
            "httpMethodNotAllowed",
        ),
    ] {
        let (status, body) = call(&app, method, path, Value::Null).await;
        assert_eq!(status, code);
        assert_eq!(body["error"]["code"], code.as_u16());
        assert_eq!(body["error"]["errors"][0]["reason"], reason);
    }
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from("{"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 10000).await.unwrap()).unwrap();
    assert_eq!(body["error"]["errors"][0]["reason"], "invalid");
}

#[tokio::test]
async fn query_errors_have_consistent_reason_in_jobs_and_query_requests() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, response) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT missing_column"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(response["error"]["errors"][0]["reason"], "invalidQuery");
    let (_, job) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/jobs",
        json!({"configuration":{"query":{"query":"SELECT missing_column"}}}),
    )
    .await;
    assert_eq!(job["status"]["errorResult"]["reason"], "invalidQuery");
    assert_eq!(job["status"]["errors"][0], job["status"]["errorResult"]);
}

#[tokio::test]
async fn large_query_results_are_paged() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, first) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT x FROM UNNEST(GENERATE_ARRAY(1, 1000000)) x ORDER BY RAND()", "maxResults": 2}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["totalRows"], "1000000");
    assert_eq!(first["rows"].as_array().unwrap().len(), 2);
    let id = first["jobReference"]["jobId"].as_str().unwrap();
    let token = first["pageToken"].as_str().unwrap();
    let (status, second) = call(
        &app,
        "GET",
        &format!("/bigquery/v2/projects/p/queries/{id}?maxResults=2&pageToken={token}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["rows"].as_array().unwrap().len(), 2);
    assert_ne!(first["rows"][0], second["rows"][0]);
    let (_, first_again) = call(
        &app,
        "GET",
        &format!("/bigquery/v2/projects/p/queries/{id}?maxResults=2&startIndex=0"),
        Value::Null,
    )
    .await;
    assert_eq!(first["rows"], first_again["rows"]);
    let last_path = format!("/bigquery/v2/projects/p/queries/{id}?maxResults=2&startIndex=999998");
    let (_, last) = call(&app, "GET", &last_path, Value::Null).await;
    let (_, last_again) = call(&app, "GET", &last_path, Value::Null).await;
    assert_eq!(last["rows"].as_array().unwrap().len(), 2);
    assert_eq!(last["rows"], last_again["rows"]);
    assert!(last.get("pageToken").is_none());
    let (status, _) = call(
        &app,
        "GET",
        &format!("/bigquery/v2/projects/p/queries/{id}?pageToken=invalid"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn anonymous_destination_tracks_job_lifetime() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (_, job) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/jobs",
        json!({"configuration":{"query":{"query":"SELECT 1 AS x, 2 AS y UNION ALL SELECT 3, 4"}}}),
    )
    .await;
    let dest = &job["configuration"]["query"]["destinationTable"];
    let dataset = dest["datasetId"].as_str().unwrap();
    let table = dest["tableId"].as_str().unwrap();
    let path = format!("/bigquery/v2/projects/p/datasets/{dataset}/tables/{table}");
    let (status, meta) = call(&app, "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meta["numRows"], "2");
    let (status, page) = call(
        &app,
        "GET",
        &format!("{path}/data?maxResults=1&selectedFields=y"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["rows"][0]["f"][0]["v"], "2");
    assert!(page["pageToken"].is_string());
    let id = job["jobReference"]["jobId"].as_str().unwrap();
    assert_eq!(
        call(
            &app,
            "DELETE",
            &format!("/bigquery/v2/projects/p/jobs/{id}/delete"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, "GET", &path, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn dry_run_and_failed_load_preserve_table() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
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
    let (status, result) = call(&app, "POST", &format!("{base}/jobs"), job).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
    assert_eq!(result["error"]["errors"][0]["reason"], "invalidQuery");
    let (status, result) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"dryRun":true,"query":"DELETE FROM `p.d.t` WHERE n = 5; -- no changes"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["statementType"], "DELETE");
    assert!(result.get("jobReference").is_none());
    let (status, select) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"dryRun":true,"query":"SELECT * FROM `p.d.t`"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{select}");
    assert_eq!(select["schema"]["fields"][0]["name"], "n");
    assert!(
        select["totalBytesProcessed"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    let job_id = select["jobReference"]["jobId"].as_str().unwrap();
    assert_eq!(
        call(&app, "GET", &format!("{base}/jobs/{job_id}"), Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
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
    let app = super::common::router(root.path());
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
    let app = super::common::router(root.path());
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
    let app = super::common::router(root.path());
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
    let app = super::common::router(root.path());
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

#[tokio::test]
async fn query_job_metadata_and_cte_dry_run() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    let (_, query) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT 1 AS n UNION ALL SELECT 2 AS n", "maxResults":1}),
    )
    .await;
    let id = query["jobReference"]["jobId"].as_str().unwrap();
    let (_, job) = call(&app, "GET", &format!("{base}/jobs/{id}"), Value::Null).await;
    assert_eq!(
        job["configuration"]["query"]["query"],
        "SELECT 1 AS n UNION ALL SELECT 2 AS n"
    );
    assert_eq!(job["statistics"]["query"]["statementType"], "SELECT");
    assert!(job["statistics"]["creationTime"].as_str().is_some());
    let (_, second) = call(
        &app,
        "GET",
        &format!("{base}/queries/{id}?startIndex=1&maxResults=1"),
        Value::Null,
    )
    .await;
    assert_eq!(second["rows"][0]["f"][0]["v"], "2");
    let (status, cancelled) =
        call(&app, "POST", &format!("{base}/jobs/{id}/cancel"), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["job"]["status"]["state"], "DONE");
    let (_, dry)=call(&app,"POST",&format!("{base}/jobs"),json!({"configuration":{"dryRun":true,"query":{"query":"WITH t AS (SELECT 3 AS n) SELECT n FROM t"}}})).await;
    assert_eq!(dry["status"]["state"], "DONE");
    assert!(dry["status"].get("errorResult").is_none(), "{dry}");
}

#[tokio::test]
async fn job_references_preserve_location_and_reject_invalid_ids_before_execution() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    for reference in [
        json!({"jobId":""}),
        json!({"jobId":"has space"}),
        json!({"jobId":"bad/id"}),
        json!({"jobId":"a".repeat(1025)}),
        json!({"jobId":"ok","projectId":"wrong"}),
    ] {
        let (status, error) = call(&app, "POST", &format!("{base}/jobs"),
            json!({"jobReference":reference,"configuration":{"query":{"query":"CREATE SCHEMA never_created"}}})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
        assert_eq!(error["error"]["errors"][0]["reason"], "invalid");
    }
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{base}/datasets/never_created"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (_, job) = call(&app, "POST", &format!("{base}/jobs"),
        json!({"jobReference":{"jobId":"my_job-1","location":"EU"},"configuration":{"query":{"query":"SELECT * FROM d.missing"}}})).await;
    assert_eq!(job["jobReference"]["location"], "EU");
    assert!(
        job["status"]["errorResult"]["message"]
            .as_str()
            .unwrap()
            .ends_with("location EU"),
        "{job}"
    );
    for (method, path) in [
        ("GET", "queries/my_job-1"),
        ("GET", "jobs/my_job-1"),
        ("POST", "jobs/my_job-1/cancel"),
        ("DELETE", "jobs/my_job-1/delete"),
    ] {
        let (status, error) = call(
            &app,
            method,
            &format!("{base}/{path}?location=US"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    }
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{base}/jobs/my_job-1?location=eu"),
            Value::Null
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, response) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT 1","location":"us-east1"}),
    )
    .await;
    assert_eq!(response["location"], "us-east1");
    assert_eq!(response["jobReference"]["location"], response["location"]);
    assert!(response["queryId"].is_string());
}

#[tokio::test]
async fn sessions_are_isolated_and_internal_configuration_cannot_be_injected() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    let mut sessions = Vec::new();
    for n in [1, 2] {
        let (_, response) = call(&app, "POST", &format!("{base}/queries"), json!({"query":format!("CREATE TEMPORARY TABLE x(n INT64) AS SELECT {n}"),"createSession":true})).await;
        let id = response["jobReference"]["jobId"].as_str().unwrap();
        let (_, job) = call(&app, "GET", &format!("{base}/jobs/{id}"), Value::Null).await;
        assert!(job["configuration"]["query"].get("__sessionId").is_none());
        sessions.push(
            job["statistics"]["sessionInfo"]["sessionId"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    for (index, id) in sessions.iter().enumerate() {
        let (_, response) = call(&app, "POST", &format!("{base}/queries"), json!({"query":"SELECT n FROM x", "connectionProperties":[{"key":"session_id","value":id}]})).await;
        assert_eq!(response["rows"][0]["f"][0]["v"], (index + 1).to_string());
        let (status, _) = call(&app, "POST", "/bigquery/v2/projects/other/queries", json!({"query":"SELECT n FROM x", "connectionProperties":[{"key":"session_id","value":id}]})).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = call(
            &app,
            "POST",
            &format!("{base}/queries"),
            json!({"query":"SELECT n FROM x", "__sessionId":id}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (status, _) = call(&app, "POST", &format!("{base}/queries"), json!({"query":"CREATE SCHEMA should_not_exist", "connectionProperties":[{"key":"session_id","value":"unknown"}]})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{base}/datasets/should_not_exist"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn failed_session_creation_does_not_consume_session_capacity() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let path = "/bigquery/v2/projects/p/queries";
    for _ in 0..129 {
        let (status, _) = call(&app, "POST", path, json!({"query":"CREATE TEMPORARY TABLE x(n INT64) AS SELECT 'bad'", "createSession":true})).await;
        assert!(!status.is_success());
    }
    let (status, _) = call(
        &app,
        "POST",
        path,
        json!({"query":"SELECT 1", "createSession":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn jobs_infer_and_enforce_dataset_locations() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset(
            "p",
            json!({"datasetReference":{"datasetId":"eu"},"location":"EU"}),
        )
        .unwrap();
    engine.create_table("p", "eu", json!({"tableReference":{"tableId":"source"},"schema":{"fields":[{"name":"x","type":"INTEGER"}]}})).unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let base = "/bigquery/v2/projects/p";
    let source = json!({"projectId":"p","datasetId":"eu","tableId":"source"});
    for config in [
        json!({"copy":{"sourceTable":source,"destinationTable":{"projectId":"p","datasetId":"eu","tableId":"copy"}}}),
        json!({"extract":{"sourceTable":source,"destinationUris":["gs://bucket/out.csv"]}}),
    ] {
        let (_, job) = call(
            &app,
            "POST",
            &format!("{base}/jobs"),
            json!({"configuration":config}),
        )
        .await;
        assert_eq!(job["jobReference"]["location"], "EU");
        assert!(job["status"]["errorResult"].is_null(), "{job}");
        let (_, job) = call(
            &app,
            "POST",
            &format!("{base}/jobs"),
            json!({"jobReference":{"location":"US"},"configuration":config}),
        )
        .await;
        assert_eq!(job["status"]["errorResult"]["reason"], "notFound");
    }
    let (status, _) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT * FROM eu.source","dryRun":true,"location":"US"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn dry_run_binds_queries_without_execution_or_cached_jobs() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    for sql in ["SELECT 1 / 0, ';' AS s; /* ; */", "SELECT missing_column;"] {
        let valid = !sql.contains("missing_column");
        for (path, request) in [
            ("queries", json!({"dryRun":true,"query":sql})),
            (
                "jobs",
                json!({"jobReference":{"jobId":"probe"},"configuration":{"dryRun":true,"query":{"query":sql}}}),
            ),
        ] {
            let (status, result) = call(&app, "POST", &format!("{base}/{path}"), request).await;
            if valid {
                assert_eq!(status, StatusCode::OK, "{result}");
                assert!(result.get("rows").is_none());
                assert_eq!(
                    if path == "jobs" {
                        &result["statistics"]["query"]
                    } else {
                        &result
                    }["totalBytesProcessed"],
                    "0"
                );
            } else {
                assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
                assert_eq!(result["error"]["errors"][0]["reason"], "invalidQuery");
                assert_eq!(
                    result["error"]["message"],
                    "Unrecognized name: missing_column at [1:8]"
                );
            }
        }
    }
    let (_, list) = call(&app, "GET", &format!("{base}/jobs"), Value::Null).await;
    assert_eq!(list["jobs"], json!([]));
}

#[tokio::test]
async fn multiple_source_copy_is_atomic() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    for name in ["one", "two", "dest"] {
        call(&app,"POST",&format!("{base}/datasets/d/tables"),json!({"tableReference":{"tableId":name},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).await;
    }
    for (name, value) in [("one", 1), ("two", 2), ("dest", 9)] {
        call(
            &app,
            "POST",
            &format!("{base}/datasets/d/tables/{name}/insertAll"),
            json!({"rows":[{"json":{"n":value}}]}),
        )
        .await;
    }
    let config = |second: &str| json!({"configuration":{"copy":{"sourceTables":[{"datasetId":"d","tableId":"one"},{"datasetId":"d","tableId":second}],"destinationTable":{"datasetId":"d","tableId":"dest"},"writeDisposition":"WRITE_TRUNCATE"}}});
    let (_, failed) = call(&app, "POST", &format!("{base}/jobs"), config("missing")).await;
    assert!(failed["status"]["errorResult"].is_object());
    let (_, before) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/dest/data"),
        Value::Null,
    )
    .await;
    assert_eq!(before["rows"][0]["f"][0]["v"], "9");
    let (_, done) = call(&app, "POST", &format!("{base}/jobs"), config("two")).await;
    assert!(done["status"].get("errorResult").is_none(), "{done}");
    let (_, after) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/dest/data"),
        Value::Null,
    )
    .await;
    assert_eq!(after["totalRows"], "2");
}

#[tokio::test]
async fn query_results_support_int64_timestamp_option() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    let (_,job)=call(&app,"POST",&format!("{base}/jobs"),json!({"configuration":{"query":{"query":"SELECT TIMESTAMPTZ '2024-02-29 12:34:56+00' AS ts"}}})).await;
    let id = job["jobReference"]["jobId"].as_str().unwrap();
    let (_, probe) = call(
        &app,
        "GET",
        &format!("{base}/queries/{id}?maxResults=0"),
        Value::Null,
    )
    .await;
    assert!(probe["rows"].as_array().unwrap().is_empty());
    let (_, result) = call(
        &app,
        "GET",
        &format!("{base}/queries/{id}?formatOptions.useInt64Timestamp=True"),
        Value::Null,
    )
    .await;
    assert_eq!(
        result["rows"][0]["f"][0]["v"], "1709210096000000",
        "{result}"
    );
}

#[tokio::test]
async fn null_repeated_field_is_returned_as_empty_array() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    let (_, created) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"CREATE TABLE `p.d.null_arrays` AS SELECT NULL::BIGINT[] AS items"}),
    )
    .await;
    assert!(created["error"].is_null(), "{created}");
    let (_, data) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/null_arrays/data"),
        Value::Null,
    )
    .await;
    assert_eq!(data["rows"][0]["f"][0]["v"], json!([]), "{data}");
}

#[tokio::test]
async fn nested_timestamp_encoding_preserves_microseconds() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    let schema = json!({"fields":[{"name":"record","type":"RECORD","fields":[{"name":"at","type":"TIMESTAMP"},{"name":"events","type":"RECORD","mode":"REPEATED","fields":[{"name":"at","type":"TIMESTAMP"}]}]}]});
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{base}/datasets/d/tables"),
            json!({"tableReference":{"tableId":"t"},"schema":schema})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_,insert)=call(&app,"POST",&format!("{base}/datasets/d/tables/t/insertAll"),json!({"rows":[{"json":{"record":{"at":"2024-02-29T12:34:56.123456Z","events":[{"at":"2024-02-29T12:34:56.654321Z"}]}}}]})).await;
    assert!(insert.get("insertErrors").is_none(), "{insert}");
    let (_, data) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/t/data?formatOptions.useInt64Timestamp=True"),
        Value::Null,
    )
    .await;
    assert_eq!(
        data["rows"][0]["f"][0]["v"]["f"][0]["v"], "1709210096123456",
        "{data}"
    );
    assert_eq!(
        data["rows"][0]["f"][0]["v"]["f"][1]["v"][0]["v"]["f"][0]["v"], "1709210096654321",
        "{data}"
    );
}

#[tokio::test]
async fn resumable_location_uses_request_authority() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let job =
        json!({"configuration":{"load":{"destinationTable":{"datasetId":"d","tableId":"t"}}}});
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/upload/bigquery/v2/projects/p/jobs?uploadType=resumable")
                .header("host", "public.example:8443")
                .header("x-forwarded-proto", "https")
                .header("content-type", "application/json")
                .body(Body::from(job.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["location"]
            .to_str()
            .unwrap()
            .starts_with("https://public.example:8443/upload/bigquery/v2/projects/p/jobs/")
    );
}

#[cfg(feature = "csv")]
#[tokio::test]
async fn csv_quote_and_irregular_rows_follow_load_options() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("bucket")).unwrap();
    std::fs::write(
        root.path().join("bucket/quoted.csv"),
        "'left|middle'|42\nshort\n'long'|7|ignored\n",
    )
    .unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    let job = json!({"configuration":{"load":{"destinationTable":{"datasetId":"d","tableId":"t"},"sourceUris":["gs://bucket/quoted.csv"],"sourceFormat":"CSV","fieldDelimiter":"|","quote":"'","allowJaggedRows":true,"ignoreUnknownValues":true,"schema":{"fields":[{"name":"text","type":"STRING"},{"name":"n","type":"INTEGER"}]}}}});
    let (_, job) = call(&app, "POST", &format!("{base}/jobs"), job).await;
    assert!(job["status"].get("errorResult").is_none(), "{job}");
    let (_, data) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/t/data"),
        Value::Null,
    )
    .await;
    assert_eq!(data["rows"][0]["f"][0]["v"], "left|middle");
    assert_eq!(data["rows"][1]["f"][1]["v"], Value::Null);
    assert_eq!(data["rows"][2]["f"][1]["v"], "7");
    std::fs::write(
        root.path().join("bucket/multiline.csv"),
        "\"first\nsecond\"|1\n",
    )
    .unwrap();
    let mut multiline = json!({"configuration":{"load":{"destinationTable":{"datasetId":"d","tableId":"multi"},"sourceUris":["gs://bucket/multiline.csv"],"sourceFormat":"CSV","fieldDelimiter":"|","schema":{"fields":[{"name":"text","type":"STRING"},{"name":"n","type":"INTEGER"}]}}}});
    let (_, rejected) = call(&app, "POST", &format!("{base}/jobs"), multiline.clone()).await;
    assert!(rejected["status"]["errorResult"].is_object());
    multiline["configuration"]["load"]["allowQuotedNewlines"] = json!(true);
    let (_, accepted) = call(&app, "POST", &format!("{base}/jobs"), multiline).await;
    assert!(
        accepted["status"].get("errorResult").is_none(),
        "{accepted}"
    );
    let (_, data) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/multi/data"),
        Value::Null,
    )
    .await;
    assert_eq!(data["rows"][0]["f"][0]["v"], "first\nsecond");
}

#[tokio::test]
async fn table_patch_preserves_rows_and_metadata() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p/datasets";
    call(
        &app,
        "POST",
        base,
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    let table = format!("{base}/d/tables/t");
    let schema = json!({"fields":[{"name":"id","type":"INTEGER"}]});
    assert_eq!(call(&app,"POST",&format!("{base}/d/tables"),json!({"tableReference":{"tableId":"t"},"description":"original","labels":{"team":"core"},"schema":schema})).await.0,StatusCode::OK);
    call(
        &app,
        "POST",
        &format!("{table}/insertAll"),
        json!({"rows":[{"json":{"id":9}}]}),
    )
    .await;
    let (status,patched)=call(&app,"PATCH",&table,json!({"schema":{"fields":[{"name":"id","type":"INTEGER"},{"name":"extra","type":"STRING"}]}})).await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["description"], "original");
    assert_eq!(patched["labels"]["team"], "core");
    let (_, data) = call(&app, "GET", &format!("{table}/data"), Value::Null).await;
    assert_eq!(data["rows"][0]["f"][0]["v"], "9");
    assert_eq!(data["rows"][0]["f"][1]["v"], Value::Null);
}

#[cfg(feature = "csv")]
#[tokio::test]
async fn completed_resumable_upload_can_be_retried_without_duplicate_rows() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    let metadata = json!({"jobReference":{"jobId":"once"},"configuration":{"load":{"destinationTable":{"datasetId":"d","tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]},"sourceFormat":"CSV"}}});
    let start = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/upload/bigquery/v2/projects/p/jobs?uploadType=resumable")
                .header("host", "localhost")
                .header("content-type", "application/json")
                .body(Body::from(metadata.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let location = start.headers()["location"]
        .to_str()
        .unwrap()
        .strip_prefix("http://localhost")
        .unwrap()
        .to_owned();
    let send = |range: &'static str, body: &'static str| {
        Request::builder()
            .method("PUT")
            .uri(&location)
            .header("content-range", range)
            .body(Body::from(body))
            .unwrap()
    };
    let first = app
        .clone()
        .oneshot(send("bytes 0-1/2", "7\n"))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let first: Value =
        serde_json::from_slice(&to_bytes(first.into_body(), 1_000_000).await.unwrap()).unwrap();
    let probe = app.clone().oneshot(send("bytes */2", "")).await.unwrap();
    assert_eq!(probe.status(), StatusCode::OK);
    let probe: Value =
        serde_json::from_slice(&to_bytes(probe.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(probe, first);
    let retry = app
        .clone()
        .oneshot(send("bytes 0-1/2", "7\n"))
        .await
        .unwrap();
    assert_eq!(retry.status(), StatusCode::OK);
    let retry: Value =
        serde_json::from_slice(&to_bytes(retry.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(retry, first);
    let conflict = app
        .clone()
        .oneshot(send("bytes 0-1/2", "8\n"))
        .await
        .unwrap();
    assert_eq!(conflict.status(), StatusCode::BAD_REQUEST);
    let wrong_total = app.clone().oneshot(send("bytes */3", "")).await.unwrap();
    assert_eq!(wrong_total.status(), StatusCode::BAD_REQUEST);
    let (_, rows) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/t/data"),
        Value::Null,
    )
    .await;
    assert_eq!(rows["totalRows"], "1");
}

#[tokio::test]
async fn resumable_upload_rejects_bad_ranges_without_losing_progress() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/upload/bigquery/v2/projects/p/jobs?uploadType=resumable")
                .header("host", "localhost")
                .body(Body::from(json!({"configuration":{"load":{}}}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let location = response.headers()["location"]
        .to_str()
        .unwrap()
        .replace("http://localhost", "");
    for (uri, expected) in [
        (
            "/upload/bigquery/v2/projects/p/jobs/missing".to_owned(),
            StatusCode::NOT_FOUND,
        ),
        (
            location.replace("/projects/p/", "/projects/other/"),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }
    for (range, body, expected) in [
        ("bytes 0-1/4", "ab", StatusCode::PERMANENT_REDIRECT),
        ("bytes */4", "", StatusCode::PERMANENT_REDIRECT),
        ("bytes 0-1/4", "ab", StatusCode::PERMANENT_REDIRECT),
        ("bytes 0-1/4", "zz", StatusCode::BAD_REQUEST),
        ("bytes 3-3/4", "d", StatusCode::BAD_REQUEST),
        ("bytes 2-2/5", "c", StatusCode::BAD_REQUEST),
        ("bytes 2-3/4", "c", StatusCode::BAD_REQUEST),
        ("bytes */4", "x", StatusCode::BAD_REQUEST),
        ("invalid", "", StatusCode::BAD_REQUEST),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(&location)
                    .header("content-range", range)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{range} {body}");
        if expected == StatusCode::PERMANENT_REDIRECT {
            assert_eq!(response.headers()["range"], "bytes=0-1");
        }
    }
}

#[tokio::test]
async fn query_job_destination_and_default_dataset() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"source"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    engine
        .insert("p", "d", "source", &[json!({"n":42})])
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let job = json!({"configuration":{"query":{"query":"SELECT n FROM source","defaultDataset":{"projectId":"p","datasetId":"d"},"destinationTable":{"projectId":"p","datasetId":"d","tableId":"dest"}}}});
    let (status, result) = call(&app, "POST", "/bigquery/v2/projects/p/jobs", job.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(result["status"].get("errorResult").is_none(), "{result}");
    assert_eq!(
        result["configuration"]["query"]["destinationTable"],
        job["configuration"]["query"]["destinationTable"]
    );
    assert_eq!(
        engine
            .read_table("p", "d", "dest", 0, 10)
            .unwrap()
            .total_rows,
        1
    );
    let (_, missing) = call(&app, "POST", "/bigquery/v2/projects/p/jobs", json!({"configuration":{"query":{"query":"SELECT * FROM missing","defaultDataset":{"datasetId":"d"}}}})).await;
    assert_eq!(missing["status"]["state"], "DONE");
    assert!(missing["status"]["errorResult"].is_object());
}

#[tokio::test]
async fn upload_start_validates_metadata_and_multipart_framing() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (upload_type, content_type, body) in [
        ("unknown", "application/json", "{}"),
        ("resumable", "application/json", "not json"),
        ("resumable", "application/json", "{}"),
        ("multipart", "multipart/related", ""),
        ("multipart", "multipart/related; boundary=", ""),
        ("multipart", "multipart/related; boundary=x", "bad"),
        (
            "multipart",
            "multipart/related; boundary=x",
            "--x\r\nheader\r\n\r\n{}\r\n--x--",
        ),
        (
            "multipart",
            "multipart/related; boundary=x",
            "--x\r\nheader\r\n\r\n{}\r\n--x\r\nheader\r\n\r\ndata",
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/upload/bigquery/v2/projects/p/jobs?uploadType={upload_type}"
                    ))
                    .header("content-type", content_type)
                    .header("host", "localhost")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "{upload_type}: {body}"
        );
    }
}

#[tokio::test]
async fn invalid_job_configurations_report_errors() {
    let engine = bq_engine::Engine::open(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for config in [
        json!({"copy":{}}),
        json!({"copy":{"sourceTables":[],"destinationTable":{}}}),
        json!({"copy":{"sourceTables":[],"destinationTable":{"datasetId":"d"}}}),
        json!({"copy":{"sourceTables":[{}],"destinationTable":{"datasetId":"d","tableId":"t"}}}),
        json!({"copy":{"sourceTables":[{"datasetId":"d"}],"destinationTable":{"datasetId":"d","tableId":"t"}}}),
        json!({"query":{}}),
        json!({"query":{"query":"SELECT 1","destinationTable":{}}}),
        json!({"query":{"query":"SELECT 1","destinationTable":{"datasetId":"d"}}}),
    ] {
        let (status, job) = call(
            &app,
            "POST",
            "/bigquery/v2/projects/p/jobs",
            json!({"configuration":config}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{config}");
        assert!(job["status"]["errorResult"].is_object(), "{config}: {job}");
    }
    let (status, _) = call(&app, "POST", "/bigquery/v2/projects/p/jobs", json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn insert_all_reports_stopped_rows_and_nested_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p/datasets";
    call(
        &app,
        "POST",
        base,
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    call(&app, "POST", &format!("{base}/d/tables"), json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"r","type":"RECORD","fields":[{"name":"required","type":"STRING","mode":"REQUIRED"}]}]}})).await;
    let path = format!("{base}/d/tables/t/insertAll");
    let rows = json!([{"json":{"r":{"required":"ok"}}},{"json":{"r":{}}},{"json":{"r":{"required":"ok","extra":1}}}]);
    let (_, response) = call(&app, "POST", &path, json!({"rows":rows})).await;
    assert_eq!(
        response["insertErrors"][0]["errors"][0]["reason"],
        "stopped"
    );
    assert_eq!(
        response["insertErrors"][1]["errors"][0]["message"],
        "Required field r.required cannot be null"
    );
    assert_eq!(
        response["insertErrors"][2]["errors"][0]["message"],
        "unknown field r.extra"
    );
    let (_, data) = call(&app, "GET", &format!("{base}/d/tables/t/data"), Value::Null).await;
    assert_eq!(data["totalRows"], "0");
    let (_, response) = call(
        &app,
        "POST",
        &path,
        json!({"rows":rows,"skipInvalidRows":true,"ignoreUnknownValues":true}),
    )
    .await;
    assert_eq!(response["insertErrors"].as_array().unwrap().len(), 1);
    assert_eq!(response["insertErrors"][0]["index"], 1);
    let (_, data) = call(&app, "GET", &format!("{base}/d/tables/t/data"), Value::Null).await;
    assert_eq!(data["totalRows"], "2");
}

#[tokio::test]
async fn row_access_policy_metadata_lifecycle() {
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("data.duckdb");
    let make_app = || {
        bq_rest::router(
            bq_engine::Engine::open(Some(&db)).unwrap(),
            bq_export::Destinations::new(root.path().to_owned(), None),
        )
    };
    let base = "/bigquery/v2/projects/p/datasets/d/tables/t";
    {
        let app = make_app();
        assert_eq!(
            call(
                &app,
                "POST",
                "/bigquery/v2/projects/p/datasets",
                json!({"datasetReference":{"datasetId":"d"}})
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(call(&app, "POST", "/bigquery/v2/projects/p/datasets/d/tables", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).await.0, StatusCode::OK);
        let path = format!("{base}/rowAccessPolicies");
        let value = json!({"rowAccessPolicyReference":{"policyId":"p1"},"filterPredicate":"n > 1","grantees":["user:a@example.com"]});
        let (status, created) = call(&app, "POST", &path, value.clone()).await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["rowAccessPolicyReference"]["datasetId"], "d");
        assert!(created.get("grantees").is_none() && created.get("__iam").is_none());
        assert_eq!(
            call(&app, "POST", &path, value).await.0,
            StatusCode::CONFLICT
        );
        let iam = format!("{path}/p1:getIamPolicy");
        let (_, policy) = call(&app, "POST", &iam, json!({})).await;
        assert_eq!(
            policy["bindings"][0]["members"],
            json!(["user:a@example.com"])
        );
        let (_, permissions) = call(
            &app,
            "POST",
            &format!("{path}/p1:testIamPermissions"),
            json!({"permissions":["bigquery.rowAccessPolicies.get"]}),
        )
        .await;
        assert_eq!(
            permissions["permissions"],
            json!(["bigquery.rowAccessPolicies.get"])
        );
        assert_eq!(
            call(
                &app,
                "PUT",
                &format!("{path}/p1"),
                json!({"filterPredicate":"n > 2"})
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            call(
                &app,
                "POST",
                &path,
                json!({"rowAccessPolicyReference":{"policyId":"p2"},"filterPredicate":"TRUE"})
            )
            .await
            .0,
            StatusCode::OK
        );
        let (_, list) = call(&app, "GET", &format!("{path}?pageSize=1"), Value::Null).await;
        assert_eq!(list["rowAccessPolicies"].as_array().unwrap().len(), 1);
        assert_eq!(list["nextPageToken"], "1");
        let (_, table) = call(&app, "GET", base, Value::Null).await;
        assert!(table.get("__row_policies").is_none());
        assert_eq!(
            call(&app, "PATCH", base, json!({"description":"changed"}))
                .await
                .0,
            StatusCode::OK
        );
    }
    {
        let app = make_app();
        let path = format!("{base}/rowAccessPolicies");
        let (_, policy) = call(&app, "GET", &format!("{path}/p1"), Value::Null).await;
        assert_eq!(policy["filterPredicate"], "n > 2");
        assert_eq!(
            call(&app, "DELETE", &format!("{path}/p1"), Value::Null)
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, "DELETE", &format!("{path}/p2"), Value::Null)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            call(
                &app,
                "POST",
                &format!("{path}:batchDelete"),
                json!({"policyIds":["p2"],"force":true})
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, "GET", &format!("{path}/p2"), Value::Null)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&app, "DELETE", base, Value::Null).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(call(&app, "POST", "/bigquery/v2/projects/p/datasets/d/tables", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).await.0, StatusCode::OK);
        let (_, list) = call(&app, "GET", &path, Value::Null).await;
        assert_eq!(list["rowAccessPolicies"], json!([]));
    }
}

#[tokio::test]
async fn lists_jobs_with_filters_and_pagination() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for id in ["z", "a"] {
        let (status, _) = call(
            &app,
            "POST",
            "/bigquery/v2/projects/p/jobs",
            json!({"jobReference":{"jobId":id},"configuration":{"query":{"query":"SELECT 1"}}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    }
    let path = "/bigquery/v2/projects/p/jobs";
    let (status, list) = call(&app, "GET", path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["jobs"][0]["jobReference"]["jobId"], "a");
    let time = list["jobs"][0]["statistics"]["creationTime"]
        .as_str()
        .unwrap();
    let (_, filtered) = call(
        &app,
        "GET",
        &format!(
            "{path}?minCreationTime={time}&stateFilter=running&stateFilter=done&projection=minimal"
        ),
        Value::Null,
    )
    .await;
    assert_eq!(filtered["jobs"].as_array().unwrap().len(), 1);
    assert!(filtered["jobs"][0].get("configuration").is_none());
    let (_, filtered) = call(
        &app,
        "GET",
        &format!("{path}?parentJobId=none"),
        Value::Null,
    )
    .await;
    assert_eq!(filtered["jobs"].as_array().unwrap().len(), 0);
    let (_, first) = call(&app, "GET", &format!("{path}?maxResults=1"), Value::Null).await;
    let (_, second) = call(
        &app,
        "GET",
        &format!(
            "{path}?maxResults=1&pageToken={}",
            first["nextPageToken"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(second["jobs"][0]["jobReference"]["jobId"], "z");
    let (status, _) = call(
        &app,
        "GET",
        &format!("{path}?pageToken=invalid"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn range_tabledata_preserves_bounds() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    call(&app, "POST", &format!("{base}/datasets/d/tables"), json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"r","type":"RANGE","rangeElementType":{"type":"DATE"}}]}})).await;
    call(
        &app,
        "POST",
        &format!("{base}/datasets/d/tables/t/insertAll"),
        json!({"rows":[{"json":{"r":"[2020-01-01, 2020-02-01)"}}]}),
    )
    .await;
    let (status, result) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/t/data"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["rows"][0]["f"][0]["v"], "[2020-01-01, 2020-02-01)");
}

#[tokio::test]
async fn picosecond_timestamps_preserve_values_and_wire_precision() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    call(
        &app,
        "POST",
        &format!("{base}/datasets"),
        json!({"datasetReference":{"datasetId":"d"}}),
    )
    .await;
    call(&app, "POST", &format!("{base}/datasets/d/tables"), json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"ts","type":"TIMESTAMP","timestampPrecision":"12"}]}})).await;
    let (status, body) = call(
        &app,
        "POST",
        &format!("{base}/datasets/d/tables/t/insertAll"),
        json!({"rows":[{"json":{"ts":"1969-12-31T23:59:59.999999000001Z"}}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("insertErrors").is_none(), "{body}");
    let (_, full) = call(
        &app,
        "GET",
        &format!(
            "{base}/datasets/d/tables/t/data?formatOptions.timestampOutputFormat=ISO8601_STRING"
        ),
        Value::Null,
    )
    .await;
    assert_eq!(
        full["rows"][0]["f"][0]["v"],
        "1969-12-31T23:59:59.999999000001Z"
    );
    let (_, micros) = call(
        &app,
        "GET",
        &format!("{base}/datasets/d/tables/t/data?formatOptions.useInt64Timestamp=true"),
        Value::Null,
    )
    .await;
    assert_eq!(micros["rows"][0]["f"][0]["v"], "-1");
    let (_, query) = call(&app, "POST", &format!("{base}/queries"), json!({"query":"SELECT CAST('1969-12-31T23:59:59.999999000001Z' AS TIMESTAMP(12)) AS ts", "formatOptions":{"timestampOutputFormat":"ISO8601_STRING"}})).await;
    assert_eq!(
        query["rows"][0]["f"][0]["v"],
        "1969-12-31T23:59:59.999999000001Z"
    );
}

#[tokio::test]
async fn table_free_query_cache_reuses_snapshots_and_renders_requested_format() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let base = "/bigquery/v2/projects/p";
    let sql = "SELECT TIMESTAMP '2025-01-01 00:00:00 UTC' AS ts";
    let (_, first) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":sql,"useQueryCache":true}),
    )
    .await;
    let (_, second) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":sql,"useQueryCache":true,"formatOptions":{"useInt64Timestamp":true}}),
    )
    .await;
    let first_id = first["jobReference"]["jobId"].as_str().unwrap();
    let second_id = second["jobReference"]["jobId"].as_str().unwrap();
    let (_, first_job) = call(&app, "GET", &format!("{base}/jobs/{first_id}"), Value::Null).await;
    let (_, second_job) = call(
        &app,
        "GET",
        &format!("{base}/jobs/{second_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(first_job["statistics"]["query"]["cacheHit"], false);
    assert_eq!(second_job["statistics"]["query"]["cacheHit"], true);
    assert_eq!(first["rows"][0]["f"][0]["v"], "1735689600.000000000");
    assert_eq!(second["rows"][0]["f"][0]["v"], "1735689600000000");
    let (_, bypass) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":sql,"useQueryCache":false}),
    )
    .await;
    let id = bypass["jobReference"]["jobId"].as_str().unwrap();
    let (_, job) = call(&app, "GET", &format!("{base}/jobs/{id}"), Value::Null).await;
    assert_ne!(job["statistics"]["query"]["cacheHit"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn query_deadlines_and_cancellation_leave_other_jobs_responsive() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let expensive = "SELECT SUM(a.i + b.i) FROM range(1000000) a(i) CROSS JOIN range(1000000) b(i)";
    let (status, pending) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":expensive,"timeoutMs":1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pending["jobComplete"], false);
    let id = pending["jobReference"]["jobId"].as_str().unwrap();
    let (_, running) = call(
        &app,
        "GET",
        &format!("/bigquery/v2/projects/p/jobs/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(running["status"]["state"], "RUNNING");
    let (_, pending_results) = call(
        &app,
        "GET",
        &format!("/bigquery/v2/projects/p/queries/{id}?timeoutMs=1"),
        Value::Null,
    )
    .await;
    assert_eq!(pending_results["jobComplete"], false);
    let (_, second) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":expensive,"timeoutMs":1}),
    )
    .await;
    let second_id = second["jobReference"]["jobId"].as_str().unwrap();
    let (_, other) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT 42"}),
    )
    .await;
    assert_eq!(other["rows"][0]["f"][0]["v"], "42");
    let (status, _) = call(
        &app,
        "POST",
        &format!("/bigquery/v2/projects/p/jobs/{id}/cancel"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let path = format!("/bigquery/v2/projects/p/jobs/{id}");
    let done = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let (_, job) = call(&app, "GET", &path, Value::Null).await;
            if job["status"]["state"] == "DONE" {
                break job;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(done["status"]["errorResult"]["reason"], "stopped");
    let second_path = format!("/bigquery/v2/projects/p/jobs/{second_id}");
    let (_, second) = call(&app, "GET", &second_path, Value::Null).await;
    assert_eq!(second["status"]["state"], "RUNNING");
    let (status, _) = call(&app, "POST", &format!("{second_path}/cancel"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let (_, job) = call(&app, "GET", &second_path, Value::Null).await;
            if job["status"]["state"] == "DONE" {
                assert_eq!(job["status"]["errorResult"]["reason"], "stopped");
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let (status, _) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":expensive,"jobTimeoutMs":"20","timeoutMs":3000}),
    )
    .await;
    assert_eq!(status.as_u16(), 499);
    let (status, result) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT 7"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["rows"][0]["f"][0]["v"], "7");
    for sql in [
        "LOOP EXECUTE IMMEDIATE 'SELECT SUM(a.i + b.i) FROM range(1000000) a(i) CROSS JOIN range(1000000) b(i)'; END LOOP;",
        "DECLARE i INT64 DEFAULT 0; LOOP SET i = i + 1; END LOOP;",
    ] {
        let (status, _) = call(
            &app,
            "POST",
            "/bigquery/v2/projects/p/queries",
            json!({"query":sql,"jobTimeoutMs":"20","timeoutMs":3000}),
        )
        .await;
        assert_eq!(status.as_u16(), 499);
    }
    let large_query = format!(
        "SELECT {}",
        (0..10_000)
            .map(|i| format!("{i} AS c{i}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let (status, _) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":large_query,"jobTimeoutMs":"1","timeoutMs":3000}),
    )
    .await;
    assert_eq!(status.as_u16(), 499);
    for timeout in [
        json!("-1"),
        json!("18446744073709551615"),
        json!("bad"),
        json!(-2),
    ] {
        let (status, _) = call(
            &app,
            "POST",
            "/bigquery/v2/projects/p/queries",
            json!({"query":"SELECT 1", "jobTimeoutMs":timeout}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    for timeout in [json!(-1), json!("3"), json!(u64::MAX)] {
        let (status, _) = call(
            &app,
            "POST",
            "/bigquery/v2/projects/p/queries",
            json!({"query":"SELECT 1", "timeoutMs":timeout}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let running_app = app.clone();
    let insert = tokio::spawn(async move {
        call(&running_app, "POST", "/bigquery/v2/projects/p/jobs", json!({"jobReference":{"jobId":"cancel_me"},"configuration":{"query":{"query":expensive}}})).await
    });
    let path = "/bigquery/v2/projects/p/jobs/cancel_me";
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let (status, job) = call(&app, "GET", path, Value::Null).await;
            if status == StatusCode::OK && job["status"]["state"] == "RUNNING" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let (_, dry_run) = call(&app, "POST", "/bigquery/v2/projects/p/jobs", json!({"jobReference":{"jobId":"cancel_me"},"configuration":{"dryRun":true,"query":{"query":"SELECT 1"}}})).await;
    assert_eq!(dry_run["status"]["state"], "DONE");
    let (status, _) = call(&app, "POST", &format!("{path}/cancel"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (_, stopped) = tokio::time::timeout(std::time::Duration::from_secs(5), insert)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stopped["status"]["errorResult"]["reason"], "stopped");
}

#[tokio::test]
async fn parameterized_bignumeric_insert_dry_run_and_duplicate_job() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let (_, _) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":"CREATE TABLE `p.d.b` (v BIGNUMERIC(5,2))"}),
    )
    .await;
    let sql = "INSERT INTO `p.d.b` (v) SELECT BIGNUMERIC '1.125'";
    let (status, _) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":sql,"dryRun":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(engine.table_row_count("p", "d", "b").unwrap(), 0);
    let body = json!({"jobReference":{"jobId":"once"},"configuration":{"query":{"query":sql}}});
    let (status, job) = call(&app, "POST", "/bigquery/v2/projects/p/jobs", body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(job["status"]["state"], "DONE");
    assert!(job["status"]["errorResult"].is_null());
    let (status, _) = call(&app, "POST", "/bigquery/v2/projects/p/jobs", body).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(engine.table_row_count("p", "d", "b").unwrap(), 1);
    let (status, rows) = call(
        &app,
        "POST",
        "/bigquery/v2/projects/p/queries",
        json!({"query":"SELECT v FROM `p.d.b`"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rows["schema"]["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(rows["rows"][0]["f"][0]["v"], "1.13");
}

#[tokio::test]
async fn uncached_queries_include_sanitized_estimates() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"v","type":"INTEGER"}]}})).unwrap();
    engine
        .query("p", "INSERT INTO d.t VALUES (1), (2)", &json!({}))
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let base = "/bigquery/v2/projects/p";
    let sql = "SELECT SUM(v) AS private_alias FROM d.t";
    for enabled in [true, false] {
        let (status, result) = call(
            &app,
            "POST",
            &format!("{base}/queries"),
            json!({"query":sql,"useQueryCache":enabled}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let id = result["jobReference"]["jobId"].as_str().unwrap();
        let (_, job) = call(&app, "GET", &format!("{base}/jobs/{id}"), Value::Null).await;
        let stats = &job["statistics"]["query"];
        if enabled {
            assert!(stats.get("queryPlan").is_none());
        } else {
            assert!(
                stats["queryPlan"].as_array().is_some_and(|p| !p.is_empty()),
                "{stats}"
            );
            assert!(
                stats["totalBytesProcessed"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
                    > 0
            );
            assert!(!stats["queryPlan"].to_string().contains("private_alias"));
        }
    }
    let (_, session) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT 1", "createSession":true}),
    )
    .await;
    let id = session["jobReference"]["jobId"].as_str().unwrap();
    let (_, job) = call(&app, "GET", &format!("{base}/jobs/{id}"), Value::Null).await;
    let session_id = job["statistics"]["sessionInfo"]["sessionId"]
        .as_str()
        .unwrap();
    let connection = json!([{"key":"session_id", "value":session_id}]);
    let (status, _) = call(&app, "POST", &format!("{base}/queries"), json!({"query":"SELECT ERROR('test')", "useQueryCache":false, "connectionProperties":connection})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, result) = call(
        &app,
        "POST",
        &format!("{base}/queries"),
        json!({"query":"SELECT 42", "useQueryCache":false, "connectionProperties":connection}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["rows"][0]["f"][0]["v"], "42");
}
