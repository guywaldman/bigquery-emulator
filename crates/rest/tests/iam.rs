use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn iam_policies_are_persistent_metadata_with_etags() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    engine.create_routine("p","d",json!({"routineReference":{"routineId":"r"},"routineType":"SCALAR_FUNCTION","definitionBody":"1"})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine.clone(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    async fn call(app: &axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
        let response = app
            .clone()
            .oneshot(
                Request::post(path)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        (status, value)
    }
    for kind in ["tables/t", "routines/r"] {
        let path = format!("/bigquery/v2/projects/p/datasets/d/{kind}");
        let requested = json!({"permissions":["bigquery.tables.get", "bigquery.tables.update"]});
        assert_eq!(
            call(
                &app,
                &format!("{path}:testIamPermissions"),
                requested.clone()
            )
            .await,
            (StatusCode::OK, requested)
        );
        assert_eq!(
            call(
                &app,
                &format!("{path}:testIamPermissions"),
                json!({"permissions":[["bigquery.tables.get"]]})
            )
            .await,
            (
                StatusCode::OK,
                json!({"permissions":["bigquery.tables.get"]})
            )
        );
        for invalid in [
            json!({"permissions":[[]]}),
            json!({"permissions":[[["bigquery.tables.get"]]]}),
            json!({"permissions":[["bigquery.tables.get"], "bigquery.tables.update"]}),
            json!({"permissions":[["*"]]}),
        ] {
            assert_eq!(
                call(&app, &format!("{path}:testIamPermissions"), invalid)
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        assert_eq!(
            call(
                &app,
                &format!("{path}:testIamPermissions"),
                json!({"permissions":["*"]})
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        let (status, old) = call(&app, &format!("{path}:getIamPolicy"), json!({})).await;
        assert_eq!(status, StatusCode::OK);
        let policy = json!({"etag":old["etag"],"bindings":[{"role":"roles/bigquery.dataViewer","members":["user:test@example.com"]}]});
        let (status, saved) = call(
            &app,
            &format!("{path}:setIamPolicy"),
            json!({"policy":policy}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(saved["etag"], old["etag"]);
        assert_eq!(
            call(&app, &format!("{path}:getIamPolicy"), json!({}))
                .await
                .1,
            saved
        );
        assert_eq!(
            call(
                &app,
                &format!("{path}:setIamPolicy"),
                json!({"policy":policy})
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
    }
    for kind in ["tables/missing", "routines/missing"] {
        let path = format!("/bigquery/v2/projects/p/datasets/d/{kind}:testIamPermissions");
        assert_eq!(
            call(&app, &path, json!({"permissions":["bigquery.tables.get"]})).await,
            (StatusCode::OK, json!({"permissions":[]}))
        );
    }
    let response = app
        .clone()
        .oneshot(
            Request::get("/bigquery/v2/projects/p/serviceAccount")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["email"], "bigquery-p@emulator.invalid");
    engine
        .update_table("p", "d", "t", json!({"description":"updated"}), false)
        .unwrap();
    assert!(
        engine
            .get_table("p", "d", "t")
            .unwrap()
            .get("__iam")
            .is_none()
    );
    assert_eq!(
        engine.iam_policy("p", "d", "t", false, None).unwrap()["bindings"][0]["role"],
        "roles/bigquery.dataViewer"
    );
    assert!(
        engine
            .get_routine("p", "d", "r")
            .unwrap()
            .get("__iam")
            .is_none()
    );
}

#[tokio::test]
async fn dataset_listing_filters_labels_and_hidden_names() {
    let engine = bq_engine::Engine::open(None).unwrap();
    for (name, team) in [("visible", "a"), ("_hidden", "a"), ("other", "b")] {
        engine
            .create_dataset(
                "p",
                json!({"datasetReference":{"datasetId":name},"labels":{"team":team}}),
            )
            .unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    for (query, expected) in [
        ("filter=labels.team%3Aa", vec!["visible"]),
        (
            "filter=labels.team%3Aa&all=true",
            vec!["_hidden", "visible"],
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get(format!("/bigquery/v2/projects/p/datasets?{query}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        let names: Vec<_> = body["datasets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["datasetReference"]["datasetId"].as_str().unwrap())
            .collect();
        assert_eq!(names, expected);
    }
}
