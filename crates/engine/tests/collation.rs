#![cfg(not(feature = "collation"))]

use bq_engine::Engine;
use serde_json::json;

#[test]
fn collation_reports_unavailable_when_disabled() {
    let error = Engine::open(None)
        .unwrap()
        .query(
            "p",
            "SELECT STARTS_WITH(COLLATE('AbC', 'und:ci'), 'a')",
            &json!({}),
        )
        .err()
        .unwrap();
    assert!(matches!(error, bq_engine::Error::InvalidQuery(_)));
}
