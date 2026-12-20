use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: Router) -> (StatusCode, Value) {
    let request = json!({"query":"SELECT @p AS v", "useLegacySql":false, "parameterMode":"NAMED", "queryParameters":[{"name":"p", "parameterType":{"type":"UINT64"}, "parameterValue":{"value":"18446744073709551615"}}]});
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
    let body =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    (status, body)
}

#[tokio::test]
async fn unsigned_parameters_are_confined_to_the_googlesql_adapter() {
    let root = tempfile::tempdir().unwrap();
    let adapter = bq_rest::googlesql_router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let (status, body) = query(adapter).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["rows"][0]["f"][0]["v"], "18446744073709551615");
    let rest = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let (status, _) = query(rest).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn unsigned_parameter_preserves_type_in_union_and_window_sum() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::googlesql_router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT SUM(v) OVER () AS s FROM (SELECT @p AS v UNION ALL SELECT 2)";
    for (value, expected_status) in [
        ("3", StatusCode::OK),
        ("18446744073709551615", StatusCode::BAD_REQUEST),
    ] {
        let request = json!({"query":query,"useLegacySql":false,"parameterMode":"NAMED","queryParameters":[{"name":"p","parameterType":{"type":"UINT64"},"parameterValue":{"value":value}}]});
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(request.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(status, expected_status, "{body}");
        if status == StatusCode::OK {
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["rows"][0]["f"][0]["v"], "5");
        }
    }
    let request = json!({"query":"SELECT SUM(v) OVER () AS s FROM (SELECT ? AS v UNION ALL SELECT 2)","useLegacySql":false,"parameterMode":"POSITIONAL","queryParameters":[{"parameterType":{"type":"UINT64"},"parameterValue":{"value":"3"}}]});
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
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "5");
}
