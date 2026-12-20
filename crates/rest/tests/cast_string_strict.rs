use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn strict_string_casts() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, expected) in [
        (
            "SELECT SAFE_CAST('1.5' AS INT64) AS i,SAFE_CAST('yes' AS BOOL) AS b,CAST('TrUe' AS BOOL) AS t",
            StatusCode::OK,
        ),
        ("SELECT CAST('1e3' AS INT64)", StatusCode::BAD_REQUEST),
        ("SELECT CAST('1' AS BOOL)", StatusCode::BAD_REQUEST),
    ] {
        let (status, body) = super::common::query_sql(&app, &sql).await;
        assert_eq!(status, expected, "{sql}: {body}");
        if status == StatusCode::OK {
            assert_eq!(
                body["rows"],
                json!([{"f":[{"v":null},{"v":null},{"v":"true"}]}])
            );
            assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
            assert_eq!(body["schema"]["fields"][1]["type"], "BOOLEAN");
        }
    }
}

#[tokio::test]
async fn timestamp_precision_is_checked() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for (sql, status) in [
        (
            "SELECT CAST('2024-01-01 00:00:00.1234567+00' AS TIMESTAMP) AS v",
            StatusCode::BAD_REQUEST,
        ),
        (
            "SELECT SAFE_CAST('2024-01-01 00:00:00.1234567+00' AS TIMESTAMP) AS v",
            StatusCode::OK,
        ),
    ] {
        let (actual, body) = super::common::query_sql(&app, &sql).await;
        assert_eq!(actual, status, "{body}");
        if status == StatusCode::OK {
            assert_eq!(body["rows"], json!([{"f":[{"v":null}]}]));
            assert_eq!(body["schema"]["fields"][0]["type"], "TIMESTAMP");
        }
    }
}

#[tokio::test]
async fn cast_overflow_reports_the_value() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, body) =
        super::common::query_sql(&app, "SELECT CAST(9223372036854775808 AS INT64)").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body["error"]["message"],
        "INT64 cast out of range: 9223372036854775808"
    );
}
