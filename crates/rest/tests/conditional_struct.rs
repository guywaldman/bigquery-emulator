use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn conditional_and_concat_struct_schemas_follow_first_operand() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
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
        let res = app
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
        let status = res.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 1_000_000).await.unwrap()).unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema"]["fields"][0]["fields"][0]["name"], "a");
        assert_eq!(body["schema"]["fields"][0]["fields"][0]["type"], "FLOAT");
        assert_eq!(body["rows"][0]["f"][0]["v"]["f"], expected);
    }
    let query = "WITH q AS (SELECT [STRUCT(11 AS a,111 AS b)] l, [STRUCT(22.5 AS c,222 AS d)] r) SELECT ARRAY_CONCAT(l,r) v FROM q";
    let res = app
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
    let status = res.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(res.into_body(), 1_000_000).await.unwrap()).unwrap();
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
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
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
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"][0]["f"][0]["v"], expected, "{body}");
        assert_eq!(body["schema"]["fields"][0]["type"], expected_type, "{body}");
    }
}

#[tokio::test]
async fn nested_untyped_null_uses_later_struct_field_names() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "WITH q AS (SELECT IF(FALSE,STRUCT(NULL AS nested),NULL) n, IF(FALSE,STRUCT(STRUCT(11 AS a,111 AS b) AS nested),NULL) l, STRUCT(STRUCT(22 AS c,222 AS d) AS nested) r) SELECT COALESCE(n,l,r) v FROM q";
    let r = app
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
    assert_eq!(status, StatusCode::OK, "{body}");
    let fields = &body["schema"]["fields"][0]["fields"][0]["fields"];
    assert_eq!(fields.as_array().unwrap().len(), 2);
    assert_eq!(fields[0]["name"], "a");
    assert_eq!(
        body["rows"][0]["f"][0]["v"]["f"][0]["v"]["f"],
        json!([{"v":"22"},{"v":"222"}])
    );
}
