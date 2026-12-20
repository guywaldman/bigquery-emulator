use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn script_variable_names_preserve_aliases() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let response = super::common::query(app, json!({"query":"DECLARE iterations INT64 DEFAULT 2; SELECT STRUCT(iterations AS iterations) AS result;", "useLegacySql":false})).await;
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":{"f":[{"v":"2"}]}}]}]));
    assert_eq!(
        body["schema"]["fields"][0]["fields"][0]["name"],
        "iterations"
    );
}

#[tokio::test]
async fn script_variables_respect_nested_column_scope() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let cases = [
        (
            "DECLARE x INT64 DEFAULT 99; SELECT (SELECT x FROM UNNEST([7]) x) AS inner_value,x AS outer_value;",
            json!([{"f":[{"v":"7"},{"v":"99"}]}]),
        ),
        (
            "DECLARE d DATE DEFAULT DATE '2024-02-17'; SELECT EXTRACT(DAY FROM d) AS v;",
            json!([{"f":[{"v":"17"}]}]),
        ),
        (
            "DECLARE n INT64 DEFAULT 1; SELECT offset FROM UNNEST([1,2]) WITH OFFSET ORDER BY offset OFFSET n;",
            json!([{"f":[{"v":"1"}]}]),
        ),
    ];
    for (sql, expected) in cases {
        let (status, body) = super::common::query_sql(&app, &sql).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"], expected, "{body}");
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    }
}
