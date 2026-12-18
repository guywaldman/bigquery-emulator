use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn unpivot_preserves_order_and_partial_nulls() {
    let root = tempfile::tempdir().unwrap();
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE t AS SELECT 1 AS id, NULL AS a, 2 AS b, 3 AS c, 4 AS d",
            &json!({}),
        )
        .unwrap();
    let app = bq_rest::router(
        engine,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let query = "SELECT * FROM t UNPIVOT((x, y) FOR z IN ((a,b),(c,d))) ORDER BY z";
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
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":null},{"v":"2"},{"v":"a_b"}]},{"f":[{"v":"1"},{"v":"3"},{"v":"4"},{"v":"c_d"}]}])
    );
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["id", "x", "y", "z"]
    );
}
