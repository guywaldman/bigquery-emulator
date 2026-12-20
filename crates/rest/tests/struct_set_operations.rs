use axum::http::StatusCode;
use serde_json::json;
#[tokio::test]
async fn intersect_structs_use_positional_fields() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query =
        "SELECT STRUCT(11 AS a,111 AS b) v INTERSECT DISTINCT SELECT STRUCT(11.0 AS c,111 AS d) v";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "a");
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["type"], "FLOAT");
    assert_eq!(
        body["rows"][0]["f"][0]["v"]["f"],
        json!([{"v":"11.0"},{"v":"111"}])
    );
}

#[tokio::test]
async fn union_struct_columns_uses_positional_fields() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for query in [
        "CREATE TABLE structs AS SELECT STRUCT(11 AS a, 111 AS b) l, STRUCT(22.5 AS c, 222 AS d) r",
        "SELECT l AS v FROM structs UNION ALL SELECT r FROM structs",
    ] {
        let (status, body) =
            super::common::query_json(app.clone(), json!({"query":query,"useLegacySql":false}))
                .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if query.starts_with("SELECT") {
            assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "a");
            assert_eq!(body["schema"]["fields"][0]["fields"][0]["type"], "FLOAT");
            assert_eq!(
                body["rows"][1]["f"][0]["v"]["f"],
                json!([{"v":"22.5"},{"v":"222"}])
            );
        }
    }
}

#[tokio::test]
async fn leading_null_preserves_struct_names_in_union() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "SELECT NULL v UNION ALL SELECT STRUCT(11 AS a,111 AS b) UNION ALL SELECT STRUCT(22 AS c,222 AS d)";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["schema"]["fields"][0]["fields"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "a");
    assert_eq!(
        body["rows"][2]["f"][0]["v"]["f"],
        json!([{"v":"22"},{"v":"222"}])
    );
}
