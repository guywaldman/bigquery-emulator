use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn nested_query_blocks_keep_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (query, expected, typ) in [
        (
            "SELECT SUM(s.a) FROM (\n SELECT STRUCT(20 AS a) s\n UNION ALL SELECT STRUCT(22 AS b)\n)",
            "42",
            "INTEGER",
        ),
        (
            "SELECT SUM(s.a.b) FROM (\n SELECT STRUCT(STRUCT(20 AS b) AS a) s\n UNION ALL SELECT STRUCT(STRUCT(22 AS y) AS x)\n)",
            "42",
            "INTEGER",
        ),
        (
            "SELECT SUM(s[OFFSET(0)].a) FROM (\n SELECT [STRUCT(20 AS a)] s\n UNION ALL SELECT [STRUCT(22 AS b)]\n)",
            "42",
            "INTEGER",
        ),
        (
            "SELECT COUNT(*) FROM (\n SELECT STRUCT(42 AS a) s\n UNION DISTINCT SELECT STRUCT(42 AS b)\n)",
            "1",
            "INTEGER",
        ),
        (
            "SELECT COUNT(*) FROM (\n SELECT STRUCT(42 AS a) s\n INTERSECT DISTINCT SELECT STRUCT(42 AS b)\n)",
            "1",
            "INTEGER",
        ),
        (
            "SELECT COUNT(*) FROM (\n SELECT STRUCT(42 AS a) s\n EXCEPT DISTINCT SELECT STRUCT(42 AS b)\n)",
            "0",
            "INTEGER",
        ),
        (
            "SELECT TYPEOF(s.a) FROM (\n SELECT STRUCT(1 AS a) s\n UNION ALL SELECT STRUCT(NUMERIC \"2\" AS b)\n) LIMIT 1",
            "NUMERIC",
            "STRING",
        ),
        (
            "SELECT COUNT(*) FROM (\n SELECT MOD(x,2) AS x,COUNT(*) n\n FROM UNNEST([1,2,3,4]) x GROUP BY x\n)",
            "2",
            "INTEGER",
        ),
        (
            "SELECT COUNT(*) FROM (\n SELECT LOWER(x) AS x,COUNT(*) n\n FROM UNNEST([\"A\",\"a\",\"B\",\"b\"]) x GROUP BY x\n)",
            "2",
            "INTEGER",
        ),
        (
            "SELECT MAX(n) FROM (\n SELECT MOD(x,2) AS x,COUNT(*) n\n FROM UNNEST([1,2,3,4,5]) x GROUP BY x\n)",
            "3",
            "INTEGER",
        ),
        (
            "SELECT k FROM (\n SELECT x AS k,COUNT(*) n\n FROM UNNEST([1,1,2]) x GROUP BY k HAVING n=2\n)",
            "1",
            "INTEGER",
        ),
        (
            "SELECT COUNT(*) FROM (\n SELECT x AS k,SUM(x) AS x\n FROM UNNEST([1,1,2,2]) x GROUP BY k HAVING x>2\n)",
            "1",
            "INTEGER",
        ),
        (
            "SELECT COUNT(*) FROM (\n SELECT ROW_NUMBER() OVER(ORDER BY x) AS x\n FROM UNNEST([10,20,30]) x QUALIFY x=2\n)",
            "1",
            "INTEGER",
        ),
        (
            "SELECT a+b FROM (\n SELECT t.s.* FROM (\n SELECT STRUCT(20 AS a,22 AS b) s\n ) t\n)",
            "42",
            "INTEGER",
        ),
        (
            "SELECT a+b FROM (\n SELECT s.inner_struct.* FROM (\n SELECT STRUCT(STRUCT(20 AS a,22 AS b) AS inner_struct) s\n )\n)",
            "42",
            "INTEGER",
        ),
        (
            "SELECT a+b FROM (\n SELECT (STRUCT(20 AS a,22 AS b)).*\n)",
            "42",
            "INTEGER",
        ),
        (
            "SELECT a+b FROM (\n SELECT arr[OFFSET(0)].*\n FROM (SELECT [STRUCT(20 AS a,22 AS b)] arr)\n)",
            "42",
            "INTEGER",
        ),
        (
            "SELECT a FROM (\n SELECT t.s.* EXCEPT(b)\n FROM (SELECT STRUCT(42 AS a,99 AS b) s) t\n)",
            "42",
            "INTEGER",
        ),
    ] {
        let r = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":query,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = r.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 1_000_000).await.unwrap()).unwrap();
        assert_eq!(status, StatusCode::OK, "{query}: {body}");
        assert_eq!(body["rows"][0]["f"][0]["v"], expected, "{query}: {body}");
        assert_eq!(body["schema"]["fields"][0]["type"], typ, "{query}: {body}");
    }
}
