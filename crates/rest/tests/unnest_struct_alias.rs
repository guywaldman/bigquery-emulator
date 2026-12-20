use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn aliased_struct_elements_expose_fields() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let query = "WITH t AS (SELECT * FROM UNNEST([STRUCT(1 AS a, 'x' AS b), STRUCT(2, 'y')]) AS r) SELECT * FROM t ORDER BY a";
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
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "STRING");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"x"}]},{"f":[{"v":"2"},{"v":"y"}]}])
    );
}

#[tokio::test]
async fn struct_array_paths_and_quantified_values_remain_scalars() {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (query, fields, rows) in [
        (
            "SELECT v FROM UNNEST([STRUCT(1 AS x),STRUCT(2),STRUCT(3)].x) AS v ORDER BY v",
            vec!["INTEGER"],
            json!([{"f":[{"v":"1"}]},{"f":[{"v":"2"}]},{"f":[{"v":"3"}]}]),
        ),
        (
            "SELECT STRUCT(1, 'a') = ALL UNNEST([STRUCT(1, 'a'),STRUCT(2, 'b')]) AS a, STRUCT(1) = ANY (STRUCT(1),STRUCT(2)) AS b",
            vec!["BOOLEAN", "BOOLEAN"],
            json!([{"f":[{"v":"false"},{"v":"true"}]}]),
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
        assert!(status.is_success(), "{body}");
        assert_eq!(body["rows"], rows);
        assert_eq!(
            body["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            fields
        );
    }
}
