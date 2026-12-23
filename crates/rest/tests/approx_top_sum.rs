use axum::{body::to_bytes, http::StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn top_sum_field_has_numeric_value_and_type() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT APPROX_TOP_SUM(x, w, 1)[OFFSET(0)].sum AS total FROM (SELECT 'a' AS x, 2 AS w UNION ALL SELECT 'a', 3 UNION ALL SELECT 'b', 1)";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "5");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
}

#[tokio::test]
async fn array_agg_null_modifiers() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (modifier, expected) in [("IGNORE", "2"), ("RESPECT", "3")] {
        let sql = format!(
            "SELECT ARRAY_LENGTH(ARRAY_AGG(x {modifier} NULLS)) AS n FROM UNNEST([1,NULL,2]) x"
        );
        let response =
            super::common::query(app.clone(), json!({"query":sql,"useLegacySql":false})).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["rows"][0]["f"][0]["v"], expected);
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    }
}

#[tokio::test]
async fn group_by_all_excludes_window_projection() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT x, COUNT(*) AS n, ROW_NUMBER() OVER (ORDER BY x) AS rn FROM UNNEST([1,1,2]) x GROUP BY ALL ORDER BY x";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"], json!([{"v":"1"},{"v":"2"},{"v":"1"}]));
    assert_eq!(body["rows"][1]["f"], json!([{"v":"2"},{"v":"1"},{"v":"2"}]));
    assert_eq!(body["schema"]["fields"][2]["type"], "INTEGER");
}

#[tokio::test]
async fn pipe_aggregate_and_strict_corresponding() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, first) in [
        (
            "FROM UNNEST([1,1,2]) x |> AGGREGATE COUNT(*) AS n GROUP AND ORDER BY x DESC",
            json!([{"v":"2"},{"v":"1"}]),
        ),
        (
            "SELECT 1 AS a, 2 AS b UNION ALL STRICT CORRESPONDING SELECT 3 AS b, 4 AS a",
            json!([{"v":"1"},{"v":"2"}]),
        ),
    ] {
        let response =
            super::common::query(app.clone(), json!({"query":sql,"useLegacySql":false})).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(body["rows"][0]["f"], first);
        assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    }
}

#[tokio::test]
async fn top_sum_accepts_float_weights() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT APPROX_TOP_SUM(x,w,2)[OFFSET(0)].sum AS v FROM (SELECT 'a' AS x,1.5 AS w UNION ALL SELECT 'a',2.5 UNION ALL SELECT 'b',1.0)";
    let response = super::common::query(app, json!({"query":sql,"useLegacySql":false})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    assert_eq!(body["rows"][0]["f"][0]["v"], "4.0");
    assert_eq!(body["schema"]["fields"][0]["type"], "FLOAT");
}
