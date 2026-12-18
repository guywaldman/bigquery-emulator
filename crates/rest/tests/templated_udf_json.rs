use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn templated_udf_preserves_json_fields_and_struct_values() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = r#"CREATE TEMP FUNCTION f(x ANY TYPE) AS (x.a); SELECT f(JSON '{"a":42}') j, f(STRUCT(42 AS a)) s, f(JSON '{"a":null}') n, f(JSON '{}') missing;"#;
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
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["JSON", "INTEGER", "JSON", "JSON"]
    );
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"42"},{"v":"42"},{"v":"null"},{"v":null}])
    );
}

#[tokio::test]
async fn composed_json_udfs_return_structs_in_aggregates() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = r#"CREATE TEMP FUNCTION field(x ANY TYPE) AS (JSON_VALUE(x.a)); CREATE TEMP FUNCTION label(x ANY TYPE) AS (CASE WHEN field(x) = '1' THEN STRUCT('one' AS label, 1 AS weight) ELSE STRUCT('other' AS label, 0 AS weight) END); SELECT label(j).label AS label, SUM(label(j).weight) AS total FROM UNNEST([JSON '{"a":1}',JSON '{"a":2}',JSON '{"a":1}']) j GROUP BY label ORDER BY label;"#;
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
    assert_eq!(body["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"one"},{"v":"2"}]},{"f":[{"v":"other"},{"v":"0"}]}])
    );
}

#[tokio::test]
async fn script_results_preserve_nested_json_types_and_nulls() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = r#"DECLARE unused INT64 DEFAULT 1; SELECT STRUCT(JSON 'null' AS j) AS s, [JSON 'null', JSON '{"x":1}'] AS a, CAST(NULL AS JSON) AS missing;"#;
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
    assert_eq!(body["schema"]["fields"][0]["fields"][0]["type"], "JSON");
    assert_eq!(body["schema"]["fields"][1]["type"], "JSON");
    assert_eq!(body["schema"]["fields"][2]["type"], "JSON");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":{"f":[{"v":"null"}]}},{"v":[{"v":"null"},{"v":"{\"x\":1}"}]},{"v":null}])
    );
}
