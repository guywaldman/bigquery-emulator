use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn struct_expression_star_preserves_schema_order() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries").header("content-type","application/json").body(Body::from(json!({"query":"SELECT t.s.* FROM (SELECT STRUCT(11 AS a,22 AS b) AS s) t", "useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"11"},{"v":"22"}]}]));
    assert_eq!(body["schema"]["fields"][0]["name"], "a");
    assert_eq!(body["schema"]["fields"][1]["name"], "b");
}

#[tokio::test]
async fn struct_star_modifiers_and_constant_expression() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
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
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":sql,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["rows"], rows, "{body}");
        assert_eq!(body["schema"]["fields"][0]["name"], "a");
    }
}
