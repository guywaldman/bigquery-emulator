use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn conditional_and_concat_struct_schemas_follow_first_operand() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (expr, expected) in [
        ("IF(FALSE,l,r)", json!([{"v":"22.5"},{"v":"222"}])),
        (
            "CASE WHEN FALSE THEN l ELSE r END",
            json!([{"v":"22.5"},{"v":"222"}]),
        ),
    ] {
        let query = format!(
            "WITH q AS (SELECT STRUCT(11 AS a,111 AS b) l,STRUCT(22.5 AS c,222 AS d) r) SELECT {expr} v FROM q"
        );
        let (status, body) =
            super::common::query_json(app.clone(), json!({"query":query,"useLegacySql":false}))
                .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "a");
        assert_eq!(body["schema"]["fields"][0]["fields"][0]["type"], "FLOAT");
        assert_eq!(body["rows"][0]["f"][0]["v"]["f"], expected);
    }
    let query = "WITH q AS (SELECT [STRUCT(11 AS a,111 AS b)] l, [STRUCT(22.5 AS c,222 AS d)] r) SELECT ARRAY_CONCAT(l,r) v FROM q";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "a");
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["type"], "FLOAT");
    assert_eq!(
        body["rows"][0]["f"][0]["v"][1]["v"]["f"],
        json!([{"v":"22.5"},{"v":"222"}])
    );
}

#[tokio::test]
async fn nested_structs_and_array_literals_keep_positional_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (query, expected, expected_type) in [
        (
            "WITH q AS (SELECT STRUCT(11 AS a,111 AS b) l, STRUCT(22 AS c,222 AS d) r) SELECT v.a FROM (SELECT IF(FALSE,l,r) v FROM q)",
            json!("22"),
            "INTEGER",
        ),
        (
            "SELECT IF(FALSE,STRUCT(STRUCT(NUMERIC '1.5' AS x) AS a),STRUCT(STRUCT(2 AS y) AS b)).a.x v",
            json!("2.000000000"),
            "NUMERIC",
        ),
    ] {
        let (status, body) =
            super::common::query_json(app.clone(), json!({"query":query,"useLegacySql":false}))
                .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"][0]["f"][0]["v"], expected, "{body}");
        assert_eq!(body["schema"]["fields"][0]["type"], expected_type, "{body}");
    }
}

#[tokio::test]
async fn nested_untyped_null_uses_later_struct_field_names() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let query = "WITH q AS (SELECT IF(FALSE,STRUCT(NULL AS nested),NULL) n, IF(FALSE,STRUCT(STRUCT(11 AS a,111 AS b) AS nested),NULL) l, STRUCT(STRUCT(22 AS c,222 AS d) AS nested) r) SELECT COALESCE(n,l,r) v FROM q";
    let (status, body) = super::common::query_sql(&app, &query).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fields = &body["schema"]["fields"][0]["fields"][0]["fields"];
    assert_eq!(fields.as_array().unwrap().len(), 2);
    assert_eq!(fields[0]["name"], "a");
    assert_eq!(
        body["rows"][0]["f"][0]["v"]["f"][0]["v"]["f"],
        json!([{"v":"22"},{"v":"222"}])
    );
}
