use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn stored_procedure_rest_lifecycle_and_call() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(&app, "CREATE SCHEMA d").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let base = "/bigquery/v2/projects/p/datasets/d/routines";
    let resource = json!({"routineReference":{"routineId":"bump"},"routineType":"PROCEDURE","language":"SQL","arguments":[{"name":"n","mode":"INOUT","dataType":{"typeKind":"INT64"}}],"definitionBody":"BEGIN SET n=n+1; END"});
    let response = app
        .clone()
        .oneshot(
            Request::post(base)
                .header("content-type", "application/json")
                .body(Body::from(resource.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    for path in [base.to_owned(), format!("{base}/bump")] {
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert!(body.to_string().contains("PROCEDURE"));
    }
    let (status, body) = super::common::query_sql(
        &app,
        "DECLARE n INT64 DEFAULT 41; CALL d.bump(n); SELECT n;",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "42");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["name"], "n");
    let (status, body) = super::common::query_sql(
        &app,
        "CREATE PROCEDURE d.answer() BEGIN SELECT 42 AS answer; END",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = super::common::query_sql(&app, "CALL d.answer()").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "42");
    assert_eq!(body["schema"]["fields"][0]["name"], "answer");
    let response = app
        .clone()
        .oneshot(
            Request::delete(format!("{base}/bump"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.status().is_success());
    let (status, _) = super::common::query_sql(&app, "CALL d.bump(1)").await;
    assert!(!status.is_success());
}

#[tokio::test]
async fn supplied_procedural_scripts_execute_through_rest() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let cases = [
        (r#"DECLARE x INT64 DEFAULT 42; SELECT x;"#, "42"),
        (r#"DECLARE x DEFAULT 42; SELECT TYPEOF(x);"#, "INT64"),
        (r#"DECLARE x INT64; SELECT IF(x IS NULL,1,0);"#, "1"),
        (r#"DECLARE x INT64 DEFAULT 1; SET x=42; SELECT x;"#, "42"),
        (r#"DECLARE x,y INT64 DEFAULT 5; SELECT x+y;"#, "10"),
        (
            r#"DECLARE x INT64; DECLARE y INT64; SET (x,y)=(10,20); SELECT x+y;"#,
            "30",
        ),
        (
            r#"DECLARE x INT64; SET x=(SELECT SUM(v) FROM UNNEST([1,2,3]) v); SELECT x;"#,
            "6",
        ),
        (
            r#"DECLARE a ARRAY<INT64> DEFAULT [1,2,3]; SELECT SUM(x) FROM UNNEST(a) x;"#,
            "6",
        ),
        (
            r#"DECLARE s STRUCT<a INT64,b STRING> DEFAULT STRUCT(42,"hello"); SELECT s.a;"#,
            "42",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 0; IF TRUE THEN SET x=42; ELSE SET x=99; END IF; SELECT x;"#,
            "42",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 0; IF FALSE THEN SET x=1; ELSEIF TRUE THEN SET x=2; ELSE SET x=3; END IF; SELECT x;"#,
            "2",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 0; CASE 2 WHEN 1 THEN SET x=10; WHEN 2 THEN SET x=20; ELSE SET x=30; END CASE; SELECT x;"#,
            "20",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 0; WHILE x<10 DO SET x=x+1; END WHILE; SELECT x;"#,
            "10",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 0; LOOP SET x=x+1; IF x=5 THEN BREAK; END IF; END LOOP; SELECT x;"#,
            "5",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 0; REPEAT SET x=x+1; UNTIL x=5 END REPEAT; SELECT x;"#,
            "5",
        ),
        (
            r#"DECLARE s INT64 DEFAULT 0; FOR r IN (SELECT x FROM UNNEST([1,2,3]) x) DO SET s=s+r.x; END FOR; SELECT s;"#,
            "6",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 0; DECLARE s INT64 DEFAULT 0; WHILE x<5 DO SET x=x+1; IF MOD(x,2)=0 THEN CONTINUE; END IF; SET s=s+x; END WHILE; SELECT s;"#,
            "9",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 10; BEGIN DECLARE y INT64 DEFAULT 20; SET x=x+y; END; SELECT x;"#,
            "30",
        ),
        (r#"EXECUTE IMMEDIATE "SELECT 42";"#, "42"),
        (
            r#"DECLARE x INT64; EXECUTE IMMEDIATE "SELECT 42" INTO x; SELECT x;"#,
            "42",
        ),
        (
            r#"DECLARE x INT64; EXECUTE IMMEDIATE "SELECT @v*2" INTO x USING 21 AS v; SELECT x;"#,
            "42",
        ),
        (
            r#"DECLARE x INT64; EXECUTE IMMEDIATE "SELECT ?+?" INTO x USING 10,20; SELECT x;"#,
            "30",
        ),
        (
            r#"CREATE TEMP TABLE t AS SELECT 42 AS x; SELECT x FROM _SESSION.t;"#,
            "42",
        ),
        (
            r#"CREATE TEMP FUNCTION twice(x ANY TYPE) AS (x+x); SELECT twice(21);"#,
            "42",
        ),
        (
            r#"DECLARE x INT64 DEFAULT 0; BEGIN SELECT ERROR("test"); EXCEPTION WHEN ERROR THEN SET x=42; END; SELECT x;"#,
            "42",
        ),
    ];
    for (index, (sql, expected)) in cases.iter().enumerate() {
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/test-project/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"query":sql}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let result: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(
            status,
            StatusCode::OK,
            "case {}: {sql}: {result}",
            index + 1
        );
        assert_eq!(
            result["rows"][0]["f"][0]["v"],
            *expected,
            "case {}: {sql}: {result}",
            index + 1
        );
        assert_eq!(
            result["schema"]["fields"][0]["type"],
            if index == 1 { "STRING" } else { "INTEGER" },
            "case {}: {sql}: {result}",
            index + 1
        );
    }
}

#[tokio::test]
async fn persistent_script_statements_survive_later_failure() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = super::common::query(app, json!({"query":"CREATE TABLE `p.d.cycle` (id INT64); INSERT INTO `p.d.cycle` VALUES (42); SELECT * FROM missing"})).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let rows = engine
        .query("p", "SELECT id FROM `p.d.cycle`", &json!({}))
        .unwrap();
    assert_eq!(rows.rows, vec![json!({"id":42})]);
}

#[tokio::test]
async fn typed_and_templated_temp_functions_preserve_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, expected, kind) in [
        (
            "CREATE TEMP FUNCTION f(x ANY TYPE) AS (x.a); SELECT f(STRUCT(42 AS a)) AS v;",
            "42",
            "INTEGER",
        ),
        (
            "CREATE TEMP FUNCTION f(x NUMERIC) RETURNS NUMERIC AS (x); SELECT f(NUMERIC '123456789.123456789') AS v;",
            "123456789.123456789",
            "NUMERIC",
        ),
    ] {
        let response = super::common::query(app.clone(), json!({"query":sql})).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["rows"][0]["f"][0]["v"], expected);
        assert_eq!(body["schema"]["fields"][0]["type"], kind);
    }
}

#[tokio::test]
async fn transaction_script_reports_executed_child_jobs() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine
        .query("p", "CREATE TABLE `p.d.t` (v INT64)", &json!({}))
        .unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "BEGIN TRANSACTION; INSERT INTO `p.d.t` VALUES (1); UPDATE `p.d.t` SET v = 2; COMMIT TRANSACTION;";
    let response = super::common::query(app.clone(), json!({"query":sql})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let result: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    let id = result["jobReference"]["jobId"].as_str().unwrap();
    let parent = app
        .clone()
        .oneshot(
            Request::get(format!("/bigquery/v2/projects/p/jobs/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let parent: Value =
        serde_json::from_slice(&to_bytes(parent.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(parent["statistics"].get("__scriptJobs").is_none());
    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/bigquery/v2/projects/p/jobs?parentJobId={id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let result: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    let jobs = result["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 4);
    assert_eq!(
        jobs.iter()
            .map(|job| job["jobReference"]["jobId"].as_str().unwrap())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4
    );
    let ids = jobs
        .iter()
        .map(|job| {
            job["statistics"]["transactionInfo"]["transactionId"]
                .as_str()
                .unwrap()
        })
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 1);
    assert!(
        jobs.iter()
            .all(|job| job["status"]["state"] == "DONE" && job["statistics"]["parentJobId"] == id)
    );
    assert_eq!(
        engine
            .query("p", "SELECT v FROM `p.d.t`", &json!({}))
            .unwrap()
            .rows,
        vec![json!({"v":2})]
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/jobs").header("content-type", "application/json").body(Body::from(json!({"jobReference":{"jobId":"script_insert"},"configuration":{"query":{"query":"SELECT 1; SELECT 2;"}}}).to_string())).unwrap()).await.unwrap();
    let job: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(job["statistics"].get("__scriptJobs").is_none());
}
