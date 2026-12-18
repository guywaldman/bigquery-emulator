use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn case_and_extrema_keep_bignumeric_type() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT CASE WHEN TRUE THEN 1 WHEN FALSE THEN NUMERIC '2.5' ELSE BIGNUMERIC '10.123456789123456789' END AS c,LEAST(a,b) AS l,TYPEOF(LEAST(a,b)) AS t,CASE WHEN TRUE THEN a ELSE b END AS column_case FROM (SELECT 2 AS a,BIGNUMERIC '10' AS b)";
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
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"2"},{"v":"BIGNUMERIC"},{"v":"2"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "BIGNUMERIC");
    assert_eq!(body["schema"]["fields"][1]["type"], "BIGNUMERIC");
    assert_eq!(body["schema"]["fields"][3]["type"], "BIGNUMERIC");
}
