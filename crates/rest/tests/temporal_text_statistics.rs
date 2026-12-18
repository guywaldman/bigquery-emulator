use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(app: &axum::Router, sql: &str) -> Value {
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
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(status, StatusCode::OK, "{sql}: {body}");
    body
}

#[tokio::test]
async fn temporal_text_and_statistics_values_and_types() {
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let body = query(&app, "SELECT CAST('29/02/2024' AS DATE FORMAT 'DD/MM/YYYY') AS d, CAST(DATE '2024-02-29' AS STRING FORMAT 'YYYYMMDD') AS s, SAFE_CAST('31/02/2024' AS DATE FORMAT 'DD/MM/YYYY') AS bad, NORMALIZE_AND_CASEFOLD('Straße') AS folded, CODE_POINTS_TO_BYTES([0,255]) AS b, UNIX_MILLIS(TIMESTAMP '1969-12-31 23:59:59.999999+00') AS ms, IS_NAN(SIGN(IEEE_DIVIDE(0,0))) AS nan").await;
    assert_eq!(
        body["rows"][0]["f"],
        json!([{"v":"2024-02-29"},{"v":"20240229"},{"v":null},{"v":"strasse"},{"v":"AP8="},{"v":"-1"},{"v":"true"}])
    );
    let types: Vec<_> = body["schema"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "DATE", "STRING", "DATE", "STRING", "BYTES", "INTEGER", "BOOLEAN"
        ]
    );
    let body = query(&app, "SELECT VAR_POP(x) AS v, IF(ABS(VAR_POP(x)-1)<0.000001,1,0) AS ok FROM UNNEST([NUMERIC '9007199254740992',NUMERIC '9007199254740994']) x").await;
    assert_eq!(body["rows"][0]["f"], json!([{"v":"1.0"},{"v":"1"}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
    let body = query(&app, "SELECT CORR(x,x) AS v FROM UNNEST([1]) x").await;
    assert!(body["rows"][0]["f"][0]["v"].is_null());
}
