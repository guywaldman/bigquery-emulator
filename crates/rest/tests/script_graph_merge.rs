use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn graph_recovery_and_merge_preserve_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let merge = "MERGE t AS target USING (SELECT 1 AS k,-1 AS v UNION ALL SELECT 2,99 UNION ALL SELECT 4,40) AS source ON target.k=source.k WHEN MATCHED AND source.v<0 THEN DELETE WHEN MATCHED AND source.v>0 THEN UPDATE SET v=source.v WHEN NOT MATCHED AND source.v>0 THEN INSERT(k,v) VALUES(source.k,source.v)";
    let cases = [
        ("DECLARE frontier ARRAY<INT64> DEFAULT [1]; DECLARE iterations INT64 DEFAULT 0; CREATE TEMP TABLE edges(src INT64,dst INT64); INSERT INTO edges VALUES(1,2),(2,3); WHILE ARRAY_LENGTH(frontier)>0 AND iterations<4 DO SET frontier=ARRAY(SELECT dst FROM edges WHERE src IN UNNEST(frontier)); SET iterations=iterations+1; END WHILE; SELECT STRUCT(iterations AS iterations,ARRAY_LENGTH(frontier) AS remaining) AS result;".to_owned(),json!([{"f":[{"v":{"f":[{"v":"3"},{"v":"0"}]}}]}])),
        ("DECLARE recovered INT64 DEFAULT 0; CREATE TEMP TABLE t(x INT64); INSERT INTO t VALUES(1); BEGIN BEGIN TRANSACTION; UPDATE t SET x=9 WHERE TRUE; SELECT ERROR('abort'); EXCEPTION WHEN ERROR THEN ROLLBACK TRANSACTION; SET recovered=1; END; SELECT recovered AS recovered,x FROM t;".to_owned(),json!([{"f":[{"v":"1"},{"v":"1"}]}])),
        (format!("CREATE TEMP TABLE t(k INT64,v INT64); INSERT INTO t VALUES(1,10),(2,20),(3,30); {merge}; {merge}; SELECT k,v FROM t ORDER BY k;"),json!([{"f":[{"v":"2"},{"v":"99"}]},{"f":[{"v":"3"},{"v":"30"}]},{"f":[{"v":"4"},{"v":"40"}]}])),
    ];
    for (sql, expected) in cases {
        let response = app
            .clone()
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
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"], expected, "{body}");
    }
}
