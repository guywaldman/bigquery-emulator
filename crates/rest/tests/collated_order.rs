#![cfg(feature = "collation")]

use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn collation_order_and_case_return_expected_values_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let sql = "SELECT x, RANK() OVER (ORDER BY x COLLATE 'en_US') AS r, CASE COLLATE(x,'und:ci') WHEN 'a' THEN 1 ELSE 0 END AS matches FROM UNNEST(['B','a','A']) x ORDER BY x COLLATE 'en_US'";
    let (status, body) = super::common::query_sql(&app, &sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["STRING", "INTEGER", "INTEGER"]
    );
    assert_eq!(
        body["rows"],
        json!([{ "f": [{"v":"a"},{"v":"1"},{"v":"1"}] },{ "f": [{"v":"A"},{"v":"2"},{"v":"1"}] },{ "f": [{"v":"B"},{"v":"3"},{"v":"0"}] }])
    );
}
