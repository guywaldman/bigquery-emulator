use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn nested_struct_paths_preserve_values_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (query, expected, ok) in [
        (
            "SELECT FLATTEN([STRUCT([STRUCT(5 AS y)] AS x), STRUCT(CAST(NULL AS ARRAY<STRUCT<y INT64>>)), STRUCT([STRUCT(6)])].x.y) AS v",
            json!([{"v":"5"},{"v":"6"}]),
            true,
        ),
        ("SELECT FLATTEN([1,2].x) AS v", json!(null), false),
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
        if ok {
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["rows"][0]["f"][0]["v"], expected);
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
        } else {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        }
    }
}

#[tokio::test]
async fn correlated_struct_array_paths_preserve_rows_and_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT id,v,o FROM (SELECT 1 AS id,[STRUCT(2 AS x),STRUCT(3 AS x)] AS a UNION ALL SELECT 2,[STRUCT(7 AS x)]) t CROSS JOIN UNNEST(t.a.x) v WITH OFFSET o ORDER BY id,o";
    let response = app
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
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["INTEGER", "INTEGER", "INTEGER"]
    );
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"2"},{"v":"0"}]},{"f":[{"v":"1"},{"v":"3"},{"v":"1"}]},{"f":[{"v":"2"},{"v":"7"},{"v":"0"}]}])
    );
}

#[tokio::test]
async fn implicit_array_sources_expand_per_outer_row() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "SELECT id,element FROM (SELECT 1 id,[2,3] arr UNION ALL SELECT 2,[7]) t, t.arr element ORDER BY id,element";
    let response = app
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
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"2"}]},{"f":[{"v":"1"},{"v":"3"}]},{"f":[{"v":"2"},{"v":"7"}]}])
    );
}

#[tokio::test]
async fn indexed_array_path_results_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (query, status) in [
        (
            "SELECT FLATTEN([STRUCT([1,2,3] AS a),STRUCT([4,5])].a[OFFSET(1)]) AS v",
            StatusCode::OK,
        ),
        (
            "SELECT FLATTEN([STRUCT([1] AS a),STRUCT([])].a[OFFSET(0)]) AS v",
            StatusCode::BAD_REQUEST,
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
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                    .unwrap();
            assert_eq!(body["rows"][0]["f"][0]["v"], json!([{"v":"2"},{"v":"5"}]));
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["schema"]["fields"][0]["mode"], "REPEATED");
        }
    }
}
