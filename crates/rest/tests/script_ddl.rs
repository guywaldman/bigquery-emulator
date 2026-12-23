use axum::http::StatusCode;

use super::common::query_sql as query;

#[tokio::test]
async fn multi_statement_schema_and_table_ddl() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let (status,body)=query(&app,"CREATE SCHEMA IF NOT EXISTS bench; CREATE TABLE bench.users AS SELECT 1 AS x; SELECT * FROM bench.users").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "SCRIPT");
    assert_eq!(body["rows"][0]["f"][0]["v"], "1");
    let (status, body) = query(&app, "CREATE SCHEMA d3; SELECT 42").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "SCRIPT");
    assert_eq!(body["rows"][0]["f"][0]["v"], "42");
    let (status, body) = query(
        &app,
        "CREATE TABLE d3.t2 AS SELECT 1 AS x; SELECT * FROM d3.t2",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "SCRIPT");
    assert_eq!(body["rows"][0]["f"][0]["v"], "1");
    let (status, _) = query(&app, "CREATE SCHEMA extra; SELECT * FROM extra.missing").await;
    assert!(!status.is_success());
    let (status, _) = query(&app, "CREATE SCHEMA extra").await;
    assert!(!status.is_success());
    let (status, body) = query(&app, "CREATE TEMP FUNCTION f(x INT64) AS (x + 1);").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "CREATE_FUNCTION");
    let (status, body) = query(
        &app,
        "CREATE TEMP FUNCTION f(x INT64) AS (x + 1); SELECT f(1)",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["statementType"], "SCRIPT");
}

#[tokio::test]
async fn persistent_ctas_with_script_variables() {
    let dir = tempfile::tempdir().unwrap();
    let app = super::common::router(dir.path());
    let (status, body) = query(&app, "CREATE SCHEMA d").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = query(
        &app,
        "DECLARE n INT64 DEFAULT 42; CREATE TABLE d.t AS SELECT n AS value; SELECT value FROM d.t",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][0]["v"], "42");
    let (status, body) = query(&app, "DECLARE n INT64 DEFAULT 7; CREATE TABLE d.lifecycle (id INT64); ALTER TABLE d.lifecycle ADD COLUMN amount INT64; INSERT INTO d.lifecycle (id,amount) VALUES (1,n); UPDATE d.lifecycle SET amount=amount+n WHERE id=1; SELECT amount FROM d.lifecycle; DROP TABLE d.lifecycle;").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "14");
    let (status, _) = query(&app, "SELECT * FROM d.lifecycle").await;
    assert!(!status.is_success());
    let (status, body) = query(&app, "SELECT value FROM d.t").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "42");
    let (status, body) = query(&app, "DECLARE n INT64 DEFAULT 7; CREATE TABLE d.typed (value INT64) AS SELECT n; SELECT value FROM d.typed").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "7");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}
