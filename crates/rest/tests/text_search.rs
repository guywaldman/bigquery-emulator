#[tokio::test]
async fn search_analyzers_and_index_metadata() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    let (status, result) = super::common::query_sql(
        &app,
        "SELECT TEXT_ANALYZE('Hello, WORLD!') AS words, SEARCH('foo.bar','foo bar') AS found",
    )
    .await;
    assert!(status.is_success(), "{result}");
    assert_eq!(result["schema"]["fields"][0]["type"], "STRING");
    assert_eq!(result["schema"]["fields"][0]["mode"], "REPEATED");
    assert_eq!(result["rows"][0]["f"][1]["v"], "true");
    let (_, result) = super::common::query_sql(&app, "SELECT SEARCH('foo',NULL)").await;
    assert!(result["error"].is_object(), "{result}");
    for sql in [
        "CREATE SCHEMA `p.d`",
        "CREATE TABLE `p.d.t` (label STRING)",
        "CREATE SEARCH INDEX idx ON `p.d.t` (ALL COLUMNS) OPTIONS(analyzer='NO_OP_ANALYZER')",
    ] {
        let (status, result) = super::common::query_sql(&app, sql).await;
        assert!(status.is_success(), "{sql}: {result}");
    }
    let (status,result)=super::common::query_sql(&app,"SELECT option_value FROM `p.d.INFORMATION_SCHEMA.SEARCH_INDEX_OPTIONS` WHERE option_name='analyzer'").await;
    assert!(status.is_success(), "{result}");
    assert_eq!(result["rows"][0]["f"][0]["v"], "NO_OP_ANALYZER");
}
