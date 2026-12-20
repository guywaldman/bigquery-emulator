use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn shared_inner_group_aggregate_values_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT g, SUM(MAX(x) GROUP BY k) AS s FROM UNNEST([STRUCT('a' AS g, 1 AS k, 10 AS x), ('a',1,20), ('b',1,30), ('b',2,4)]) GROUP BY g ORDER BY g";
    let response = app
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"a"},{"v":"20"}]},{"f":[{"v":"b"},{"v":"34"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}

#[tokio::test]
async fn multi_level_array_aggregate_values_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let sql = "SELECT ARRAY_AGG(MAX(x) GROUP BY k ORDER BY k DESC) AS a FROM UNNEST([STRUCT(1 AS k,10 AS x), (1,20), (2,30), (3,5)])";
    let response = app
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"][0]["v"],
        json!([{"v":"5"},{"v":"30"},{"v":"20"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
}
