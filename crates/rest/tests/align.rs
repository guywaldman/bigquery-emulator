use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn query(sql: &str) -> (StatusCode, Value) {
    let dir = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        bq_engine::Engine::open(None).unwrap(),
        bq_export::Destinations::new(dir.path().to_owned(), None),
    );
    let response = app
        .oneshot(
            Request::post("/bigquery/v2/projects/p/queries")
                .header("content-type", "application/json")
                .body(Body::from(json!({"query":sql}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    (status, body)
}

#[tokio::test]
async fn align_returns_values_and_types() {
    let sql = "SELECT UNIX_SECONDS(ts) t, s FROM (SELECT TIMESTAMP '1970-01-01 00:00:20+00' ts, 1 x UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:20+00', 2) ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH METRICS SUM(x) WITHIN (1 PERIOD PRECEDING) AS s) ORDER BY t";
    let (status, body) = query(sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"60"},{"v":"1"}]},{"f":[{"v":"120"},{"v":"2"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}

#[tokio::test]
async fn align_errors_are_specific() {
    for (source, period, expected) in [
        (
            "SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts UNION ALL SELECT TIMESTAMP '2020-01-01 00:00:00+00'",
            "INTERVAL 1 MINUTE",
            "Timestamp values must be unique within a partition",
        ),
        (
            "SELECT CAST(NULL AS TIMESTAMP) ts",
            "INTERVAL 1 MINUTE",
            "Timestamp value in a time-series cannot be NULL",
        ),
        (
            "SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts",
            "CAST(NULL AS INTERVAL)",
            "ALIGN PERIOD evaluated to NULL",
        ),
        (
            "SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts",
            "INTERVAL 0 SECOND",
            "ALIGN PERIOD must be positive",
        ),
        (
            "SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts",
            "INTERVAL -1 MINUTE",
            "ALIGN PERIOD must be positive",
        ),
    ] {
        let sql = format!("SELECT * FROM ({source}) ALIGN (TIMESTAMP ts PERIOD {period})");
        let (status, body) = query(&sql).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["message"], expected, "{body}");
        assert_eq!(body["error"]["errors"][0]["reason"], "invalidQuery");
    }
}

#[tokio::test]
async fn align_rejects_nonpositive_metric_bounds() {
    let source = "SELECT * FROM (SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts, 1 x)";
    for (bound, expected) in [
        (
            "0 PERIOD PRECEDING",
            "ALIGN PERIOD multiplier must be positive",
        ),
        (
            "-1 PERIOD PRECEDING",
            "ALIGN PERIOD multiplier must be positive",
        ),
        (
            "INTERVAL -1 SECOND PRECEDING",
            "ALIGN bound interval must be positive",
        ),
    ] {
        let sql = format!(
            "{source} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE METRICS SUM(x) WITHIN ({bound}) AS s)"
        );
        let (status, body) = query(&sql).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["message"], expected, "{body}");
    }
}
