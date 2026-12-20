use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn range_order_pivot_numeric_and_apply_return_expected_rest_results() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let cases = [
        (
            "SELECT ARRAY_AGG(id ORDER BY r) AS a FROM UNNEST([STRUCT(1 AS id, RANGE<DATE> '[2020-01-01, 2020-01-02)' AS r),STRUCT(2 AS id, RANGE<DATE> '[UNBOUNDED, 2020-01-02)' AS r)])",
            "INTEGER",
            json!([{"v":"2"},{"v":"1"}]),
        ),
        (
            "SELECT * FROM (SELECT k,v FROM UNNEST([STRUCT('a' AS k, NUMERIC '9007199254740992' AS v),STRUCT('a' AS k, NUMERIC '9007199254740994' AS v)])) PIVOT(AVG(v) FOR k IN ('a'))",
            "NUMERIC",
            json!("9007199254740993.000000000"),
        ),
        ("SELECT (3).APPLY(x -> x+1) AS a", "INTEGER", json!("4")),
    ];
    for (sql, typ, expected) in cases {
        let (status, body) = super::common::query_sql(&app, &sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}: {body}");
        assert_eq!(body["schema"]["fields"][0]["type"], typ);
        assert_eq!(body["rows"][0]["f"][0]["v"], expected);
    }
}
