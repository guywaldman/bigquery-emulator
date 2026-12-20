use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn grouping_ordinals_reference_literal_projection() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "WITH KeyValue AS (SELECT 1 AS key) SELECT key, 1 AS constant, GROUPING(key) AS grp_key FROM KeyValue GROUP BY GROUPING SETS(key, 2, 1) ORDER BY key";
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
    assert!(status.is_success(), "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":"1"},{"v":"1"}]},{"f":[{"v":"1"},{"v":null},{"v":"0"}]},{"f":[{"v":"1"},{"v":null},{"v":"0"}]}])
    );
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["type"] == "INTEGER")
    );
}

#[tokio::test]
async fn grouping_sets_order_nan_before_finite_values() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "WITH t AS (SELECT x FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), 2.0]) x) SELECT x, COUNT(*) AS n FROM t GROUP BY GROUPING SETS(x, ()) ORDER BY 1";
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
    assert!(status.is_success(), "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null},{"v":"3"}]},{"f":[{"v":"NaN"},{"v":"1"}]},{"f":[{"v":"1.0"},{"v":"1"}]},{"f":[{"v":"2.0"},{"v":"1"}]}])
    );
}
