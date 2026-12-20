use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, sql: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap(),
    )
}

#[tokio::test]
async fn vector_values_and_safe_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT TYPEOF(ENCODE_VECTOR(ARRAY<FLOAT>[1,2])) AS t, DECODE_VECTOR(ENCODE_VECTOR(ARRAY<FLOAT>[1,2])) AS v, SAFE.COSINE_DISTANCE(ENCODE_VECTOR(ARRAY<FLOAT>[1,2]), ENCODE_VECTOR(ARRAY<FLOAT>[0,0])) AS d").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
    assert_eq!(body["schema"]["fields"][1]["mode"], "REPEATED");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"VECTOR"},{"v":[{"v":"1"},{"v":"2"}]},{"v":null}])
    );
    let (status, body) = query(&app, "SELECT ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3], 2)").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"]["message"],
        "Input ARRAY does not have a matching array_length (3) with the dims (2)"
    );
}

#[tokio::test]
async fn typed_vector_array_preserves_elements() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT VECTOR_DIMENSION_COUNT((ARRAY<VECTOR>[ENCODE_VECTOR(ARRAY<FLOAT>[1,2])])[OFFSET(0)]) AS n").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][0]["v"], "2");
}

#[tokio::test]
async fn persistent_vector_column_rejects_wrong_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "CREATE SCHEMA d").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = query(&app, "CREATE TABLE d.t (id INT64, v VECTOR(2)) AS SELECT 1 AS id, ENCODE_VECTOR(ARRAY<FLOAT>[1.0,2.0]) AS v").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = query(
        &app,
        "INSERT INTO d.t VALUES (2, ENCODE_VECTOR(ARRAY<FLOAT>[1,2,3]))",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = query(&app, "SELECT VECTOR_DIMENSION_COUNT(v) n FROM d.t").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "2");
}

#[tokio::test]
async fn adapter_vector_fixture_setup() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::googlesql_router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "CREATE SCHEMA d").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = query(&app, "CREATE TABLE d.t (id INT64, v VECTOR(2)) AS SELECT 1 AS id, ENCODE_VECTOR(ARRAY<FLOAT>[1.0,2.0]) AS v").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let response = app.clone().oneshot(Request::post("/bigquery/v2/projects/p/queries")
        .header("content-type", "application/json")
        .body(Body::from(json!({"query":"CREATE TABLE VectorDmlTable(id INT64, v VECTOR(2)) AS SELECT 1 AS id, ENCODE_VECTOR(ARRAY<FLOAT>[1.0, 2.0]) AS v", "defaultDataset":{"projectId":"p","datasetId":"d"}, "useLegacySql":false,"timeoutMs":2000,"maxResults":100}).to_string())).unwrap()).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1_000_000).await.unwrap();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
}

#[tokio::test]
async fn float32_array_parameter_is_adapter_only() {
    let dir = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    let destinations = bq_export::Destinations::new(dir.path().to_owned(), None);
    let request = json!({"query":"SELECT VECTOR_DIMENSION_COUNT(ENCODE_VECTOR(@p)) AS n", "parameterMode":"NAMED", "queryParameters":[{"name":"p","parameterType":{"type":"ARRAY","arrayType":{"type":"FLOAT32"}},"parameterValue":{"arrayValues":[{"value":"7.0"},{"value":"8.0"}]}}]});
    for (app, expected) in [
        (
            bq_rest::googlesql_router(engine.clone(), destinations.clone()),
            StatusCode::OK,
        ),
        (
            bq_rest::router(engine, destinations),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = app
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(request.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1_000_000).await.unwrap();
        assert_eq!(status, expected, "{}", String::from_utf8_lossy(&body));
        if expected == StatusCode::OK {
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["rows"][0]["f"][0]["v"], "2");
        }
    }
}

#[tokio::test]
async fn safe_cast_nested_vectors_and_implicit_field_name() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let (status, body) = query(&app, "SELECT STRUCT(CAST(NULL AS VECTOR) AS v).v").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["name"], "v");
    assert!(body["rows"][0]["f"][0]["v"].is_null());
    let (status, body) = query(&app, "SELECT SAFE_CAST(ARRAY<VECTOR>[ENCODE_VECTOR(ARRAY<FLOAT>[1,2])] AS ARRAY<VECTOR(3)>) IS NULL AS a, (SAFE_CAST(STRUCT(ENCODE_VECTOR(ARRAY<FLOAT>[1,2]) AS v, 7 AS n) AS STRUCT<v VECTOR(3), n INT64>)).v IS NULL AS b, (SAFE_CAST(STRUCT(ENCODE_VECTOR(ARRAY<FLOAT>[1,2]) AS v, 7 AS n) AS STRUCT<v VECTOR(3), n INT64>)).n AS n").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"true"},{"v":"true"},{"v":"7"}])
    );
}
