use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn interval_results_preserve_nested_values_and_microseconds() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT [INTERVAL 1 DAY, INTERVAL -2 HOUR] AS a, INTERVAL '0.000008' SECOND / -3 AS d, CAST(INTERVAL 14 MONTH AS STRING) AS s";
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
        json!([{"v":[{"v":"0-0 1 0:0:0"},{"v":"0-0 0 -2:0:0"}]},{"v":"0-0 0 -0:0:0.000002"},{"v":"1-2 0 0:0:0"}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTERVAL");
    assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTERVAL");
    assert_eq!(body["schema"]["fields"][2]["type"], "STRING");
}

#[tokio::test]
async fn interval_expression_validates_types_and_returns_values() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query =
        "SELECT INTERVAL 10 * n + 5 DAY AS i FROM UNNEST([NULL, -2, 1]) n ORDER BY n NULLS FIRST";
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":query}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["schema"]["fields"][0]["type"], "INTERVAL");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":null}]}, {"f":[{"v":"0-0 -15 0:0:0"}]}, {"f":[{"v":"0-0 15 0:0:0"}]}])
    );
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":"SELECT INTERVAL 1.5 * 2 DAY"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn compound_intervals_preserve_parts_and_reject_out_of_range() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT INTERVAL '-20 30' MONTH TO DAY AS a, INTERVAL '28 16:15' DAY TO MINUTE AS b, INTERVAL '-100:14' MINUTE TO SECOND AS c";
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":query}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["type"] == "INTERVAL")
    );
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"-1-8 30 0:0:0"},{"v":"0-0 28 16:15:0"},{"v":"0-0 0 -1:40:14"}])
    );
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":"SELECT MAKE_INTERVAL(year => 10000, month => 1)"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["error"]["message"],
        "Interval field months '120001' is out of range -120000 to 120000"
    );
}
