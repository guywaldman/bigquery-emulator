use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn bounded_graph_paths_rest() {
    let e = bq_engine::Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query(
        "p",
        "CREATE TABLE nodes AS SELECT 1 AS id UNION ALL SELECT 2 UNION ALL SELECT 3",
        &c,
    )
    .unwrap();
    e.query(
        "p",
        "CREATE TABLE edges AS SELECT 1 AS src, 2 AS dst UNION ALL SELECT 2,3",
        &c,
    )
    .unwrap();
    e.query("p", "CREATE PROPERTY GRAPH g NODE TABLES (nodes KEY(id) LABEL N PROPERTIES(id)) EDGE TABLES (edges KEY(src,dst) SOURCE KEY(src) REFERENCES nodes(id) DESTINATION KEY(dst) REFERENCES nodes(id) LABEL E PROPERTIES(src))", &c).unwrap();
    let root = tempfile::tempdir().unwrap();
    let app = bq_rest::router(
        e,
        bq_export::Destinations::new(root.path().to_owned(), None),
    );
    let sql = "SELECT * FROM GRAPH_TABLE(`p.d.g` MATCH (a:N)-[e:E]->{1,2}(b:N) COLUMNS(a.id AS a,b.id AS b,ARRAY_LENGTH(e) AS hops)) ORDER BY a,b";
    let (status, body) = super::common::query_sql(&app, sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"2"},{"v":"1"}]},{"f":[{"v":"1"},{"v":"3"},{"v":"2"}]},{"f":[{"v":"2"},{"v":"3"},{"v":"1"}]}])
    );
    assert_eq!(body["schema"]["fields"][2]["type"], "INTEGER");
    let sql = "SELECT * FROM GRAPH_TABLE(`p.d.g` MATCH p = ANY SHORTEST (a:N)-[e:E]->{1,2}(b:N) COLUMNS(a.id AS a,b.id AS b,PATH_LENGTH(p) AS hops)) ORDER BY a,b";
    let (status, body) = super::common::query_sql(&app, sql).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([{"f":[{"v":"1"},{"v":"2"},{"v":"1"}]},{"f":[{"v":"1"},{"v":"3"},{"v":"2"}]},{"f":[{"v":"2"},{"v":"3"},{"v":"1"}]}])
    );
}
