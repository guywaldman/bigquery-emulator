use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn infinity_math_results_and_domain_errors() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for (sql, status) in [
        (
            "SELECT TAN(IEEE_DIVIDE(1,0)) AS a, LOG(IEEE_DIVIDE(-1,0),1) AS b, LOG10(IEEE_DIVIDE(-1,0)) AS c",
            StatusCode::OK,
        ),
        ("SELECT LOG(-1,2)", StatusCode::BAD_REQUEST),
    ] {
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
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                    .unwrap();
            assert_eq!(
                body["rows"][0]["f"],
                json!([{"v":"NaN"},{"v":"NaN"},{"v":"NaN"}])
            );
            for field in body["schema"]["fields"].as_array().unwrap() {
                assert_eq!(field["type"], "FLOAT");
            }
        }
    }
}

#[tokio::test]
async fn angle_conversion_decimal_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT RADIANS(NUMERIC '360') AS a, DEGREES(NUMERIC '360') AS b, RADIANS(BIGNUMERIC '360') AS c, DEGREES(BIGNUMERIC '360') AS d";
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
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"6.283185307"},{"v":"20626.480624710"},{"v":"6.28318530717958647692528676655900576839"},{"v":"20626.48062470963551564733573307786131966597"}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        vec!["NUMERIC", "NUMERIC", "BIGNUMERIC", "BIGNUMERIC"]
    );
}
