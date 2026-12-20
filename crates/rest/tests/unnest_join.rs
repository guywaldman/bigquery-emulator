use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn implicit_unnest_join_and_default_offsets() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (query, expected) in [
        (
            "SELECT a,b FROM UNNEST([1,2]) a LEFT JOIN UNNEST(ARRAY<STRING>[]) b ORDER BY a",
            json!([[{"v":"1"},{"v":null}],[{"v":"2"},{"v":null}]]),
        ),
        (
            "SELECT a,b FROM UNNEST([1,2]) a WITH OFFSET JOIN UNNEST(['x','y']) b WITH OFFSET USING (offset) ORDER BY a",
            json!([[{"v":"1"},{"v":"x"}],[{"v":"2"},{"v":"y"}]]),
        ),
    ] {
        let response = app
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
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["f"].clone())
                .collect::<Vec<_>>(),
            expected.as_array().unwrap().clone()
        );
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
        assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
    }
}

#[tokio::test]
async fn implicit_correlated_array_paths_return_per_row_results() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "WITH source AS (SELECT 1 AS id, [3,1,2] AS vals UNION ALL SELECT 2, ARRAY<INT64>[]) SELECT t.id, ARRAY(SELECT x FROM t.vals x ORDER BY x LIMIT 2) AS v FROM source AS t ORDER BY t.id";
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
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][1]["v"], json!([{"v":"1"},{"v":"2"}]));
    assert_eq!(body["rows"][1]["f"][1]["v"], json!([]));
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["mode"], "REPEATED");
}
