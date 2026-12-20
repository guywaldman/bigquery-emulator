use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn financial_script_preserves_numeric_precision() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "DECLARE i INT64 DEFAULT 0; CREATE TEMP TABLE balances(amount NUMERIC); INSERT INTO balances SELECT NUMERIC '10.000000001'; WHILE i<2 DO UPDATE balances SET amount=amount+NUMERIC '0.000000001' WHERE TRUE; SET i=i+1; END WHILE; SELECT amount FROM balances;";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([{"f":[{"v":"10.000000003"}]}]));
    assert_eq!(body["schema"]["fields"][0]["type"], "NUMERIC");
}

#[tokio::test]
async fn date_interval_expression_groups_correctly() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT DATE_ADD(DATE '2024-01-01', INTERVAL MOD(id,100) DAY) AS d,COUNT(*) AS n FROM UNNEST([1,1,2]) id GROUP BY d ORDER BY d";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"2024-01-02"},{"v":"2"}]},{"f":[{"v":"2024-01-03"},{"v":"1"}]}])
    );
    assert_eq!(body["schema"]["fields"][0]["type"], "DATE");
    assert_eq!(body["schema"]["fields"][1]["type"], "INTEGER");
}
