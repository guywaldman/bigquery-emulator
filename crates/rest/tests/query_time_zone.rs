use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap(),
    )
}
#[tokio::test]
async fn query_timezone_is_scoped_and_validated() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT UNIX_MICROS(TIMESTAMP '1970-01-01 00:00:00') AS v";
    let (status,body)=query(&app,json!({"query":sql,"useLegacySql":false,"connectionProperties":[{"key":"time_zone","value":"Pacific/Chatham"}]})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "-45900000000");
    let (status, body) = query(&app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "0");
    let (status,_)=query(&app,json!({"query":sql,"useLegacySql":false,"connectionProperties":[{"key":"time_zone","value":"invalid/zone"}]})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn timezone_casts_work_in_error_handlers_and_distinct_aggregates() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let properties = json!([{"key":"time_zone","value":"America/Los_Angeles"}]);
    let sql = "SELECT IFERROR(CAST('a' AS DATE), NULL) AS a, ISERROR(CAST('a' AS DATE)) AS b, ISERROR(ISERROR(CAST('inner' AS DATE))) AS c, NULLIFERROR(NULLIFERROR(CAST('inner' AS DATE))) AS d, CAST(TIMESTAMP '2024-01-01 01:00:00+00' AS DATE) AS local_date";
    let (status, body) = query(&app, json!({"query":sql,"connectionProperties":properties})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":null},{"v":"true"},{"v":"false"},{"v":null},{"v":"2023-12-31"}])
    );
    let sql = "SELECT STRING_AGG(DISTINCT 'a', ',' ORDER BY CAST('a' AS STRING)) AS s FROM (SELECT 1 AS x)";
    let (status, body) = query(&app, json!({"query":sql,"connectionProperties":properties})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "a");
}

#[tokio::test]
async fn system_timezone_persists_only_in_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, created) = query(
        &app,
        json!({"query":"SET @@time_zone = 'Asia/Kolkata'", "createSession":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let job_id = created["jobReference"]["jobId"].as_str().unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/bigquery/v2/projects/p/jobs/{job_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let job: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    let session = job["statistics"]["sessionInfo"]["sessionId"]
        .as_str()
        .unwrap();
    let sql = "SELECT @@time_zone AS zone, UNIX_MICROS(TIMESTAMP '1970-01-01 00:00:00') AS ts";
    let properties = json!([{"key":"session_id", "value":session}]);
    let (status, result) = query(
        &app,
        json!({"query":sql, "connectionProperties":properties}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["rows"][0]["f"][0]["v"], "Asia/Kolkata");
    assert_eq!(result["rows"][0]["f"][1]["v"], "-19800000000");
    let (status, _) = query(
        &app,
        json!({"query":"SET @@time_zone = 'invalid/zone'", "connectionProperties":properties}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, result) = query(
        &app,
        json!({"query":sql, "connectionProperties":properties}),
    )
    .await;
    assert_eq!(result["rows"][0]["f"][0]["v"], "Asia/Kolkata");
    let (_, result) = query(&app, json!({"query":sql})).await;
    assert_eq!(result["rows"][0]["f"][0]["v"], "UTC");
}

#[tokio::test]
async fn formatted_temporal_casts_return_typed_values() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT CAST('2134-05-06' AS TIMESTAMP FORMAT 'YYYY-MM-DD') AS a, CAST('2134-05-06' AS TIMESTAMP FORMAT 'YYYY-MM-DD' AT TIME ZONE '-08') AS b, CAST('2020-06-03 00:00:53.123456' AS DATETIME FORMAT 'YYYY-MM-DD HH24:MI:SS.FF6') AS c, CAST(TIMESTAMP '2020-01-01 00:00:00+00' AS STRING FORMAT 'YYYY-MM-DD HH24:MI:SS' AT TIME ZONE '-08') AS d, SAFE_CAST('bad' AS TIMESTAMP FORMAT 'YYYY-MM-DD') AS bad";
    let (status, body) = query(
        &app,
        json!({"query":sql, "connectionProperties":[{"key":"time_zone", "value":"Etc/GMT+7"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fields = body["schema"]["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["TIMESTAMP", "TIMESTAMP", "DATETIME", "STRING", "TIMESTAMP"]
    );
    let values = body["rows"][0]["f"].as_array().unwrap();
    let a = values[0]["v"].as_str().unwrap().parse::<f64>().unwrap();
    let b = values[1]["v"].as_str().unwrap().parse::<f64>().unwrap();
    assert_eq!(b - a, 3600.0);
    assert_eq!(values[2]["v"], "2020-06-03T00:00:53.123456");
    assert_eq!(values[3]["v"], "2019-12-31 16:00:00");
    assert!(values[4]["v"].is_null());
    let (status, body) = query(&app, json!({"query":"SELECT CAST('1970-01-01 05:30:00+05:30' AS TIMESTAMP FORMAT 'YYYY-MM-DD HH24:MI:SSTZH:TZM') AS ts, CAST(CAST('01:02:03.123456' AS TIME FORMAT 'HH24:MI:SS.FF4') AS STRING FORMAT 'HH24:MI:SS.FF4') AS t"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "TIMESTAMP");
    assert_eq!(body["rows"][0]["f"][0]["v"], "0.000000000");
    assert_eq!(body["rows"][0]["f"][1]["v"], "01:02:03.1235");
}
