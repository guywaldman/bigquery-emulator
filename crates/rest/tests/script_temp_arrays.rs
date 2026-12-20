use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn temporary_tables_preserve_array_values_and_nested_updates() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let cases = [
        (
            "CREATE TEMP TABLE t (a ARRAY<INT64>, n ARRAY<STRUCT<v NUMERIC>>); INSERT INTO t SELECT [1,2],[STRUCT(NUMERIC '2.5' AS v)]; UPDATE t SET a=ARRAY_CONCAT(a,[4]) WHERE TRUE; SELECT a,n FROM t;",
            json!([{"f":[{"v":[{"v":"1"},{"v":"2"},{"v":"4"}]},{"v":[{"v":{"f":[{"v":"2.500000000"}]}}]}]}]),
        ),
        (
            "CREATE TEMP TABLE t AS SELECT STRUCT(10 AS v,30 AS sibling) AS metadata; UPDATE t SET metadata.v=20 WHERE TRUE; SELECT metadata FROM t;",
            json!([{"f":[{"v":{"f":[{"v":"20"},{"v":"30"}]}}]}]),
        ),
        (
            "DECLARE factor INT64 DEFAULT 2; CREATE TEMP TABLE source(id INT64, vals ARRAY<STRUCT<v INT64>>); INSERT INTO source SELECT 1,[STRUCT(10 AS v),STRUCT(20 AS v)] UNION ALL SELECT 2,[STRUCT(30 AS v)]; CREATE TEMP TABLE expanded AS SELECT s.id,e.v*factor AS v FROM source s CROSS JOIN UNNEST(s.vals) e; SELECT id,SUM(v) AS total FROM expanded GROUP BY id ORDER BY id;",
            json!([{"f":[{"v":"1"},{"v":"60"}]},{"f":[{"v":"2"},{"v":"60"}]}]),
        ),
    ];
    for (sql, expected) in cases {
        let (status, body) = super::common::query_sql(&app, &sql).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"], expected, "{body}");
        if sql.contains("ARRAY<INT64>") {
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
            assert_eq!(body["schema"]["fields"][1]["fields"][0]["type"], "NUMERIC");
        }
    }
}
