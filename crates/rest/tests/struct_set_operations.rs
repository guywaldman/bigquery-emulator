use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
#[tokio::test]
async fn intersect_structs_use_positional_fields() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query =
        "SELECT STRUCT(11 AS a,111 AS b) v INTERSECT DISTINCT SELECT STRUCT(11.0 AS c,111 AS d) v";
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
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for query in [
        "CREATE TABLE structs AS SELECT STRUCT(11 AS a, 111 AS b) l, STRUCT(22.5 AS c, 222 AS d) r",
        "SELECT l AS v FROM structs UNION ALL SELECT r FROM structs",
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
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT NULL v UNION ALL SELECT STRUCT(11 AS a,111 AS b) UNION ALL SELECT STRUCT(22 AS c,222 AS d)";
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
