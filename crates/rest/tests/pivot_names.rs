use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn pivot_multi_aggregate_aliases_and_duplicate_keys() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine.query("p","CREATE TABLE t AS SELECT 1 AS x, 100 AS y, 8 AS z UNION ALL SELECT 2, CAST(NULL AS INT64), 9",&json!({})).unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT * FROM (SELECT x,y,z FROM t) PIVOT(COUNT(z) AS n, ANY_VALUE(x) AS a FOR y IN (100, NULL AS missing, NULL AS also_missing))";
    let response = app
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"1"},{"v":"1"},{"v":"1"},{"v":"2"},{"v":"1"},{"v":"2"}])
    );
    let fields = body["schema"]["fields"].as_array().unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "n_100",
            "a_100",
            "n_missing",
            "a_missing",
            "n_also_missing",
            "a_also_missing"
        ]
    );
    assert!(fields.iter().all(|f| f["type"] == "INTEGER"));
}
