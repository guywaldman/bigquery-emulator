use super::common::query_sql;
use axum::http::StatusCode;

#[tokio::test]
async fn linear_graph_and_dynamic_metadata() {
    let root = tempfile::tempdir().unwrap();
    let app = super::common::router(root.path());
    for sql in [
        "CREATE SCHEMA d",
        "CREATE TABLE d.nodes AS SELECT 1 AS id, 'Person' AS kind, JSON '{\"color\":\"blue\"}' AS props UNION ALL SELECT 2, NULL, JSON '{}'",
        "CREATE PROPERTY GRAPH d.g NODE TABLES (d.nodes KEY(id) LABEL Entity PROPERTIES(id) DYNAMIC LABEL (kind) DYNAMIC PROPERTIES (props))",
    ] {
        let (status, body) = query_sql(&app, sql).await;
        assert_eq!(status, StatusCode::OK, "{sql}: {body}");
    }
    let (status, body) =
        query_sql(&app, "GRAPH d.g MATCH (n) LET x=n.id*2 FILTER x>2 RETURN x").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][0]["v"], "4");
    assert_eq!(body["schema"]["fields"][0]["type"], "INTEGER");
    let (status, body) = query_sql(
        &app,
        "GRAPH d.g MATCH (n) RETURN n.id AS id, n IS LABELED Person AS person ORDER BY id",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["f"][1]["v"], "true");
    assert_eq!(body["rows"][1]["f"][1]["v"], "false");
    assert_eq!(body["schema"]["fields"][1]["type"], "BOOLEAN");
}
