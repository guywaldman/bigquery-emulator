use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn derived_array_probe_preserves_rows_and_columns() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (query, rows, columns, is_null) in [
        (
            "SELECT CAST(NULL AS ARRAY<INT64>) AS original",
            1,
            2,
            Some("true"),
        ),
        ("SELECT ARRAY<INT64>[] AS original", 1, 2, Some("false")),
        ("SELECT CAST(NULL AS ARRAY<INT64>) WHERE FALSE", 0, 2, None),
        (
            "SELECT CAST(NULL AS ARRAY<INT64>) FROM UNNEST([1,2])",
            2,
            2,
            Some("true"),
        ),
        (
            "SELECT CAST(NULL AS ARRAY<INT64>), 1 AS extra",
            1,
            3,
            Some("true"),
        ),
    ] {
        let sql = format!(
            "SELECT __bq_null_array IS NULL AS __bq_is_null, __bq_null_probe.* FROM ({query}) AS __bq_null_probe(__bq_null_array)"
        );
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
        assert_eq!(status, StatusCode::OK, "{query}: {body}");
        assert_eq!(
            body["schema"]["fields"].as_array().unwrap().len(),
            columns,
            "{query}"
        );
        assert_eq!(body["rows"].as_array().map_or(0, Vec::len), rows, "{query}");
        if let Some(expected) = is_null {
            assert_eq!(body["rows"][0]["f"][0]["v"], expected, "{query}");
        }
        assert_eq!(body["schema"]["fields"][1]["name"], "__bq_null_array");
    }
}

#[tokio::test]
async fn derived_array_probe_evaluates_volatile_value_once() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT __bq_null_array IS NULL AS __bq_is_null, __bq_null_probe.* FROM (SELECT IF(RAND() < 0.5, CAST(NULL AS ARRAY<INT64>), [1]) FROM UNNEST(GENERATE_ARRAY(1, 100))) AS __bq_null_probe(__bq_null_array)";
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"query":query,"useLegacySql":false,"maxResults":100}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 100);
    for row in rows {
        let fields = row["f"].as_array().unwrap();
        match fields[0]["v"].as_str().unwrap() {
            "true" => assert!(fields[1]["v"].is_null() || fields[1]["v"] == json!([])),
            "false" => assert_eq!(fields[1]["v"], json!([{"v":"1"}])),
            _ => panic!("unexpected null flag"),
        }
    }
}
