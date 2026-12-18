use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn get_table_reports_current_count_without_counting_views() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"n":1}), json!({"n":2})])
        .unwrap();
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"v"},"view":{"query":"SELECT n FROM `p.d.t`"}}),
        )
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (name, expected) in [("t", Some("2")), ("v", None)] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/bigquery/v2/projects/p/datasets/d/tables/{name}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(response.status().is_success());
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(value["numRows"].as_str(), expected);
    }
}

#[tokio::test]
async fn catalog_and_insert_validation() {
    use axum::http::{Method, StatusCode};
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset(
            "p",
            json!({"datasetReference":{"datasetId":"d"},"labels":{"team":"core"}}),
        )
        .unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"_hidden"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (method, uri, body, status) in [
        (
            Method::GET,
            "/bigquery/v2/projects/p/datasets?all=maybe",
            "",
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::GET,
            "/bigquery/v2/projects/p/datasets?filter=invalid",
            "",
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::GET,
            "/bigquery/v2/projects/p/datasets/missing",
            "",
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/bigquery/v2/projects/p/datasets/d/tables/t/data?selectedFields=missing",
            "",
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/bigquery/v2/projects/p/datasets/d/tables/t/insertAll",
            "{}",
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/bigquery/v2/projects/p/datasets/d/tables/t:setIamPolicy",
            "{}",
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/bigquery/v2/projects/p/queries",
            "{}",
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::GET,
            "/bigquery/v2/projects/p/jobs/missing",
            "",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{uri}");
    }
    for (query, count) in [
        ("", 1),
        ("?all=true", 2),
        ("?filter=labels.team:core", 1),
        ("?filter=labels.team:other", 0),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/bigquery/v2/projects/p/datasets{query}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(
            value["datasets"].as_array().unwrap().len(),
            count,
            "{query}"
        );
    }
    for (uri, key) in [
        ("/bigquery/v2/projects?maxResults=1", "projects"),
        (
            "/bigquery/v2/projects/p/datasets/d/tables?maxResults=1",
            "tables",
        ),
        ("/bigquery/v2/projects/p/datasets/d/routines", "routines"),
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert!(value[key].is_array(), "{uri}: {value}");
    }
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/bigquery/v2/projects/p/datasets/d?accessPolicyVersion=3")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    for (ignore, errors) in [(false, true), (true, false)] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/bigquery/v2/projects/p/datasets/d/tables/t/insertAll")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"ignoreUnknownValues":ignore,"rows":[{"json":{"n":7,"extra":"x"}}]})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(value.get("insertErrors").is_some(), errors, "{value}");
    }
    for (skip, expected_rows, expected_errors) in [(false, 1, 2), (true, 2, 1)] {
        let response = app.clone().oneshot(Request::builder().method(Method::POST).uri("/bigquery/v2/projects/p/datasets/d/tables/t/insertAll").header("content-type", "application/json").body(Body::from(json!({"skipInvalidRows":skip,"rows":[{"json":{"n":1}},{"json":{"n":"bad"}}]}).to_string())).unwrap()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(
            value["insertErrors"].as_array().unwrap().len(),
            expected_errors
        );
        assert_eq!(
            engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
            expected_rows
        );
    }
}

#[tokio::test]
async fn java_method_override_patches_catalog_resources() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for uri in [
        "/bigquery/v2/projects/p/datasets/d",
        "/bigquery/v2/projects/p/datasets/d/tables/t",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/json")
                    .header("x-http-method-override", "PATCH")
                    .body(Body::from(r#"{"description":"updated"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK, "{uri}");
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["description"], "updated");
    }
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/bigquery/v2/projects/p/datasets/d")
                .header("x-http-method-override", "DELETE")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        axum::http::StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        engine.get_dataset("p", "d").unwrap()["description"],
        "updated"
    );
    assert_eq!(
        engine.get_table("p", "d", "t").unwrap()["description"],
        "updated"
    );
}

#[tokio::test]
async fn insert_all_rejects_null_array_elements_without_partial_writes() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"j","type":"JSON","mode":"REPEATED"},{"name":"r","type":"RECORD","fields":[{"name":"xs","type":"INTEGER","mode":"REPEATED"}]}]}})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let data = json!({"rows":[{"json":{"j":[{"x":1}],"r":{"xs":[1,2]}}},{"json":{"j":[null],"r":{"xs":[]}}}]});
    let response = app
        .clone()
        .oneshot(
            Request::post("/bigquery/v2/projects/p/datasets/d/tables/t/insertAll")
                .header("content-type", "application/json")
                .body(Body::from(data.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert!(body["insertErrors"].is_array(), "{body}");
    assert_eq!(body["insertErrors"][0]["errors"][0]["reason"], "stopped");
    assert_eq!(body["insertErrors"][1]["index"], 1);
    assert_eq!(body["insertErrors"][1]["errors"][0]["reason"], "invalid");
    assert_eq!(
        body["insertErrors"][1]["errors"][0]["message"],
        "Array field j cannot contain null elements"
    );
    assert_eq!(engine.table_row_count("p", "d", "t").unwrap(), 0);
    assert!(
        engine
            .insert("p", "d", "t", &[json!({"j":[],"r":{"xs":[1,null]}})])
            .is_err()
    );
    engine
        .insert("p", "d", "t", &[json!({"j":["null"],"r":null})])
        .unwrap();
    let row = engine
        .query(
            "p",
            "SELECT JSON_TYPE(j[OFFSET(0)]) AS kind FROM `p.d.t`",
            &json!({}),
        )
        .unwrap();
    assert_eq!(row.rows[0]["kind"], "null");
}
