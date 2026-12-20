use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn struct_expression_star_preserves_schema_order() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(
        &app,
        "SELECT t.s.* FROM (SELECT STRUCT(11 AS a,22 AS b) AS s) t",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"11"},{"v":"22"}]}]));
    assert_eq!(body["schema"]["fields"][0]["name"], "a");
    assert_eq!(body["schema"]["fields"][1]["name"], "b");
}

#[tokio::test]
async fn struct_star_modifiers_and_constant_expression() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, rows) in [
        (
            "SELECT (STRUCT(11 AS a,22 AS b)).*",
            json!([{"f":[{"v":"11"},{"v":"22"}]}]),
        ),
        (
            "SELECT t.s.* EXCEPT(b) REPLACE(t.s.a*10 AS a) FROM (SELECT STRUCT(1 AS a,2 AS b,3 AS c) AS s) t",
            json!([{"f":[{"v":"10"},{"v":"3"}]}]),
        ),
    ] {
        let (status, body) = super::common::query_sql(&app, &sql).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"], rows, "{body}");
        assert_eq!(body["schema"]["fields"][0]["name"], "a");
    }
}
