use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn grouping_uses_select_alias_before_input_name() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) = super::common::query_sql(
        &app,
        "SELECT MOD(x,2) AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x GROUP BY x ORDER BY x",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.contains(&json!({"f":[{"v":"0"},{"v":"2"}]})));
    assert!(rows.contains(&json!({"f":[{"v":"1"},{"v":"2"}]})));
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}

#[tokio::test]
async fn having_and_qualify_use_output_aliases() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let cases = [
        (
            "SELECT COUNT(*) AS x FROM UNNEST([1,1,2]) x HAVING x=3",
            json!([{"f":[{"v":"3"}]}]),
        ),
        (
            "SELECT x AS orig,ROW_NUMBER() OVER(ORDER BY x DESC) AS x FROM UNNEST([10,20,30]) x QUALIFY x=2",
            json!([{"f":[{"v":"20"},{"v":"2"}]}]),
        ),
        (
            "SELECT MOD(x,2) k,COUNT(*) c FROM UNNEST([1,2,3]) x GROUP BY k HAVING c=2",
            json!([{"f":[{"v":"1"},{"v":"2"}]}]),
        ),
    ];
    for (sql, expected) in cases {
        let (status, body) = super::common::query_sql(&app, &sql).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"], expected, "{body}");
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    }
}
