use bq_engine::Engine;
use serde_json::json;

#[test]
fn bounded_graph_paths() {
    let e = Engine::open(None).unwrap();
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
        "CREATE TABLE edges AS SELECT 1 AS src, 2 AS dst, 10 AS weight UNION ALL SELECT 2,3,20",
        &c,
    )
    .unwrap();
    e.query("p", "CREATE PROPERTY GRAPH g NODE TABLES (nodes KEY(id) LABEL N PROPERTIES(id)) EDGE TABLES (edges KEY(src,dst) SOURCE KEY(src) REFERENCES nodes(id) DESTINATION KEY(dst) REFERENCES nodes(id) LABEL E PROPERTIES(weight))", &c).unwrap();
    let q = |s: &str| {
        e.query("p", s, &c)
            .unwrap_or_else(|error| panic!("{s}: {error}"))
    };
    let rows = q("SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->{1,2}(b:N) COLUMNS(a.id AS a,b.id AS b,ARRAY_LENGTH(e) AS hops,ARRAY_AGG(e.weight) AS weights)) ORDER BY a,b").rows;
    assert_eq!(
        rows,
        vec![
            json!({"a":1,"b":2,"hops":1,"weights":[10]}),
            json!({"a":1,"b":3,"hops":2,"weights":[10,20]}),
            json!({"a":2,"b":3,"hops":1,"weights":[20]})
        ]
    );
    let rows = q("SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->{0,1}(b:N) COLUMNS(a.id AS a,b.id AS b,ARRAY_LENGTH(e) AS hops)) ORDER BY a,b").rows;
    assert_eq!(
        rows,
        vec![
            json!({"a":1,"b":1,"hops":0}),
            json!({"a":1,"b":2,"hops":1}),
            json!({"a":2,"b":2,"hops":0}),
            json!({"a":2,"b":3,"hops":1}),
            json!({"a":3,"b":3,"hops":0})
        ]
    );
    let rows = q("SELECT * FROM GRAPH_TABLE(g MATCH (a:N)<-[e:E]-{2}(b:N) COLUMNS(a.id AS a,b.id AS b,ARRAY_LENGTH(e) AS hops))").rows;
    assert_eq!(rows, vec![json!({"a":3,"b":1,"hops":2})]);
    let rows = q("SELECT * FROM GRAPH_TABLE(g MATCH (a:N)(-[e:E]->{2})(b:N) COLUMNS(a.id AS a,b.id AS b,ARRAY_LENGTH(e) AS hops))").rows;
    assert_eq!(rows, vec![json!({"a":1,"b":3,"hops":2})]);
    let rows = q("SELECT * FROM GRAPH_TABLE(g MATCH (x:N)((a)-[e:E]->(b)){1,2}(y:N) COLUMNS(x.id AS x,y.id AS y,ARRAY_LENGTH(e) AS hops,ARRAY_AGG(a.id) AS heads,ARRAY_AGG(b.id) AS tails,ARRAY_AGG(e.weight) AS weights)) ORDER BY x,y").rows;
    assert_eq!(
        rows,
        vec![
            json!({"x":1,"y":2,"hops":1,"heads":[1],"tails":[2],"weights":[10]}),
            json!({"x":1,"y":3,"hops":2,"heads":[1,2],"tails":[2,3],"weights":[10,20]}),
            json!({"x":2,"y":3,"hops":1,"heads":[2],"tails":[3],"weights":[20]})
        ]
    );
    let rows = q("SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->{2}(b:N) COLUMNS(e[OFFSET(0)].weight AS first,e[OFFSET(1)].weight AS last))").rows;
    assert_eq!(rows, vec![json!({"first":10,"last":20})]);
    let rows = q("SELECT * FROM GRAPH_TABLE(g MATCH (x:N)((a)-[e:E]->(b)){0,1}(y:N) COLUMNS(x.id AS x,y.id AS y,ARRAY_LENGTH(a) AS heads,ARRAY_LENGTH(b) AS tails)) ORDER BY x,y").rows;
    assert_eq!(
        rows,
        vec![
            json!({"x":1,"y":1,"heads":0,"tails":0}),
            json!({"x":1,"y":2,"heads":1,"tails":1}),
            json!({"x":2,"y":2,"heads":0,"tails":0}),
            json!({"x":2,"y":3,"heads":1,"tails":1}),
            json!({"x":3,"y":3,"heads":0,"tails":0})
        ]
    );
    for sql in [
        "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->{1,7}(b:N) COLUMNS(a.id))",
        "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->{1,2}(b:N) COLUMNS(COUNT(*) AS n))",
        "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->{1,2}(b:N) COLUMNS(e AS edges))",
    ] {
        assert!(e.query("p", sql, &c).is_err(), "{sql}");
    }
}

#[test]
fn shortest_paths_use_node_identity_not_projected_values() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query(
        "p",
        "CREATE TABLE nodes AS SELECT x AS id, 'same' AS name FROM UNNEST([1,2,3,4]) x",
        &c,
    )
    .unwrap();
    e.query("p", "CREATE TABLE edges AS SELECT 1 AS src,2 AS dst UNION ALL SELECT 2,3 UNION ALL SELECT 1,3 UNION ALL SELECT 3,4", &c).unwrap();
    e.query("p", "CREATE PROPERTY GRAPH g NODE TABLES (nodes KEY(id) LABEL N PROPERTIES(name)) EDGE TABLES (edges KEY(src,dst) SOURCE KEY(src) REFERENCES nodes(id) DESTINATION KEY(dst) REFERENCES nodes(id) LABEL E PROPERTIES(src))", &c).unwrap();
    let sql = "SELECT * FROM GRAPH_TABLE(g MATCH p = ANY SHORTEST (x:N)((a)-[e:E]->(b)){1,3}(y:N) COLUMNS(x.name AS src,y.name AS dst,PATH_LENGTH(p) AS len)) ORDER BY len";
    let rows = e.query("p", sql, &c).unwrap().rows;
    assert_eq!(
        rows,
        vec![
            json!({"src":"same","dst":"same","len":1}),
            json!({"src":"same","dst":"same","len":1}),
            json!({"src":"same","dst":"same","len":1}),
            json!({"src":"same","dst":"same","len":1}),
            json!({"src":"same","dst":"same","len":2}),
            json!({"src":"same","dst":"same","len":2})
        ]
    );
}
