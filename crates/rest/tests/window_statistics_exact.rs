use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn numeric_window_statistics_preserve_precision_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for typ in ["NUMERIC", "BIGNUMERIC"] {
        let q = format!(
            "SELECT i, VAR_POP(x) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS p, VAR_SAMP(x) OVER (ORDER BY i ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s FROM UNNEST([STRUCT(1 AS i, {typ} '9007199254740992' AS x), (2, {typ} '9007199254740994'), (3, NULL)]) ORDER BY i"
        );
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":q,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(
            body["rows"],
            json!([{"f":[{"v":"1"},{"v":"0.0"},{"v":null}]},{"f":[{"v":"2"},{"v":"1.0"},{"v":"2.0"}]},{"f":[{"v":"3"},{"v":"0.0"},{"v":null}]}])
        );
        assert_eq!(body["schema"]["fields"][1]["type"], "FLOAT");
        assert_eq!(body["schema"]["fields"][2]["type"], "FLOAT");
    }
}

#[tokio::test]
async fn numeric_window_covariance_preserves_precision_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    for typ in ["NUMERIC", "BIGNUMERIC"] {
        let q = format!(
            "SELECT COVAR_POP(x,y) OVER () AS p, COVAR_SAMP(x,y) OVER () AS s, CORR(x,y) OVER () AS c FROM UNNEST([STRUCT({typ} '9007199254740992' AS x,1 AS y),({typ} '9007199254740994',3),(NULL,7)])"
        );
        let response = app
            .clone()
            .oneshot(
                Request::post("/bigquery/v2/projects/p/queries")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"query":q,"useLegacySql":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(
            body["rows"],
            json!([{"f":[{"v":"1.0"},{"v":"2.0"},{"v":"1.0"}]},{"f":[{"v":"1.0"},{"v":"2.0"},{"v":"1.0"}]},{"f":[{"v":"1.0"},{"v":"2.0"},{"v":"1.0"}]}])
        );
        for field in body["schema"]["fields"].as_array().unwrap() {
            assert_eq!(field["type"], "FLOAT");
        }
    }
}
