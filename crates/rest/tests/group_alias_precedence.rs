use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn grouping_uses_select_alias_before_input_name() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let response = app.oneshot(Request::post("/bigquery/v2/projects/p/queries")
        .header("content-type", "application/json")
        .body(Body::from(json!({"query":"SELECT MOD(x,2) AS x,COUNT(*) n FROM UNNEST([1,2,3,4]) x GROUP BY x ORDER BY x", "useLegacySql":false}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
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
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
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
        assert_eq!(body["rows"], expected, "{body}");
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    }
}
