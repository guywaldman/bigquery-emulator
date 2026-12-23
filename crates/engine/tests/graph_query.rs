use bq_engine::Engine;
use serde_json::json;

#[test]
fn graph_linear_filter_let_with_and_aggregation() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query("p", "CREATE TABLE nodes AS SELECT 1 AS id, 'A' AS name UNION ALL SELECT 2, 'B' UNION ALL SELECT 3, 'B'", &c).unwrap();
    e.query(
        "p",
        "CREATE PROPERTY GRAPH g NODE TABLES (nodes KEY(id) LABEL N PROPERTIES(id, name))",
        &c,
    )
    .unwrap();
    for (sql, expected) in [
        (
            "GRAPH g MATCH (n:N) FILTER n.id > 1 RETURN n.id ORDER BY id",
            vec![json!({"id":2}), json!({"id":3})],
        ),
        (
            "GRAPH g MATCH (n:N) FILTER n.id = 1 RETURN n.id, n.name",
            vec![json!({"id":1,"name":"A"})],
        ),
        (
            "GRAPH g MATCH (n:N) LET x = n.id * 2 FILTER x > 2 RETURN x ORDER BY x",
            vec![json!({"x":4}), json!({"x":6})],
        ),
        (
            "GRAPH g MATCH (n:N) WITH n.name AS name, COUNT(*) AS c FILTER c > 1 RETURN name, c",
            vec![json!({"name":"B","c":2})],
        ),
        (
            "SELECT * FROM GRAPH_TABLE(g MATCH (n:N) LET x = n.id + 1 WITH x AS value RETURN value) ORDER BY value",
            vec![json!({"value":2}), json!({"value":3}), json!({"value":4})],
        ),
    ] {
        let result = e
            .query("p", sql, &c)
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(result.rows, expected, "{sql}");
    }
    assert!(
        e.query("p", "GRAPH g MATCH (n:N) LET x = 1, y = x RETURN y", &c)
            .is_err()
    );
    assert!(
        e.query("p", "GRAPH g MATCH (n:N) WITH n.id AS id RETURN n.name", &c)
            .is_err()
    );
}

#[test]
fn dynamic_node_labels_and_properties() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query("p", "CREATE TABLE nodes AS SELECT 1 AS id, 'Person' AS kind, JSON '{\"color\":\"blue\"}' AS props UNION ALL SELECT 2, 'account', JSON '{\"shade\":null}'", &c).unwrap();
    e.query("p", "CREATE PROPERTY GRAPH g NODE TABLES (nodes KEY(id) LABEL Entity PROPERTIES(id) DYNAMIC LABEL (kind) DYNAMIC PROPERTIES (props))", &c).unwrap();
    let sql = "SELECT * FROM GRAPH_TABLE(g MATCH (n) RETURN n.id AS id, n IS LABELED person AS person, LABELS(n) AS labels, PROPERTY_EXISTS(n, color) AS color, PROPERTY_NAMES(n) AS properties) ORDER BY id";
    let rows = e
        .query("p", sql, &c)
        .unwrap_or_else(|err| panic!("{err}"))
        .rows;
    assert_eq!(
        rows,
        vec![
            json!({"id":1,"person":true,"labels":["Entity","Person"],"color":true,"properties":["color","id"]}),
            json!({"id":2,"person":false,"labels":["account","Entity"],"color":false,"properties":["id","shade"]})
        ]
    );
    let rows = e
        .query("p", "GRAPH g MATCH (n:Person) RETURN n.id AS id", &c)
        .unwrap()
        .rows;
    assert_eq!(rows, vec![json!({"id":1})]);
    e.query("p", "CREATE TABLE edges AS SELECT 1 AS id, 1 AS src, 2 AS dst, 'Knows' AS kind, JSON '{\"weight\":2}' AS props", &c).unwrap();
    e.query("p", "CREATE PROPERTY GRAPH g2 NODE TABLES (nodes KEY(id) LABEL Entity PROPERTIES(id) DYNAMIC LABEL (kind) DYNAMIC PROPERTIES (props)) EDGE TABLES (edges KEY(id) SOURCE KEY(src) REFERENCES nodes(id) DESTINATION KEY(dst) REFERENCES nodes(id) LABEL Link PROPERTIES(id) DYNAMIC LABEL (kind) DYNAMIC PROPERTIES (props))", &c).unwrap();
    let rows = e.query("p", "SELECT * FROM GRAPH_TABLE(g2 MATCH (n:Person)-[e:Knows]->() RETURN n.id AS id, LABELS(e) AS labels, PROPERTY_EXISTS(e, weight) AS present)", &c).unwrap().rows;
    assert_eq!(
        rows,
        vec![json!({"id":1,"labels":["Knows","Link"],"present":true})]
    );
}

#[test]
fn labeled_node_projection_and_filter() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let config = json!({"defaultDataset":{"datasetId":"d"}});
    e.query(
        "p",
        "CREATE TABLE person AS SELECT 1 AS id, 'Ada' AS name UNION ALL SELECT 2, 'Bob'",
        &config,
    )
    .unwrap();
    e.query("p", "CREATE PROPERTY GRAPH people NODE TABLES (person KEY(id) LABEL Human PROPERTIES(id + 10 AS code, name))", &config).unwrap();
    let sql = "SELECT g.* FROM GRAPH_TABLE(people MATCH (n:Human) WHERE n.code > 11 COLUMNS(n.code AS code, n.name AS name)) AS g";
    e.validate_query("p", sql, &config).unwrap();
    let (schema, _) = e.describe_query("p", sql, &config).unwrap();
    assert_eq!(schema["fields"][0]["name"], "code");
    assert_eq!(schema["fields"][1]["name"], "name");
    let result = e.query("p", sql, &config).unwrap();
    assert_eq!(result.rows, vec![json!({"code":12,"name":"Bob"})]);
    let result = e.query("p", "SELECT g.* FROM GRAPH_TABLE(`p.d.people` MATCH (n:Human) RETURN n.code AS code) g ORDER BY code", &config).unwrap();
    assert_eq!(result.rows, vec![json!({"code":11}), json!({"code":12})]);
    assert!(
        e.query(
            "p",
            "SELECT * FROM GRAPH_TABLE(people MATCH (n:Human)-[e]->(m) COLUMNS(n.code))",
            &config
        )
        .is_err()
    );
    let result = e
        .query("p", "SELECT 'GRAPH_TABLE(x)' AS s", &config)
        .unwrap();
    assert_eq!(result.rows, vec![json!({"s":"GRAPH_TABLE(x)"})]);
    let optional = e.query("p", "SELECT * FROM GRAPH_TABLE(people OPTIONAL MATCH (n:Human WHERE n.code > 100) RETURN n.code AS code)", &config).unwrap();
    assert_eq!(optional.rows, vec![json!({"code":null})]);
    let optional = e.query("p", "SELECT * FROM GRAPH_TABLE(people OPTIONAL MATCH (n:Human WHERE n.code > 11) RETURN n.code AS code)", &config).unwrap();
    assert_eq!(optional.rows, vec![json!({"code":12})]);
    let result = e.query("p", "SELECT 1 AS graph_table", &config).unwrap();
    assert_eq!(result.rows, vec![json!({"graph_table":1})]);
    let result = e.query("p", "SELECT * FROM GRAPH_TABLE(people MATCH (n:Human WHERE n.code > 10) WHERE n.name = 'Ada' COLUMNS(n.code AS code))", &config).unwrap();
    assert_eq!(result.rows, vec![json!({"code":11})]);
}

#[test]
fn composite_edge_keys() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query("p", "CREATE TABLE nodes AS SELECT 1 AS a, 1 AS b, 'A' AS name UNION ALL SELECT 1,2,'B' UNION ALL SELECT 2,1,'C'", &c).unwrap();
    e.query("p", "CREATE TABLE edges AS SELECT 1 AS s1, 1 AS s2, 1 AS d1, 2 AS d2, 7 AS weight UNION ALL SELECT 1,2,2,1,8 UNION ALL SELECT NULL,1,1,2,9 UNION ALL SELECT 2,1,NULL,2,10", &c).unwrap();
    e.query("p", "CREATE PROPERTY GRAPH g NODE TABLES (nodes KEY(a,b) LABEL N PROPERTIES(name, a + 1000 AS a)) EDGE TABLES (edges KEY(s1,s2,d1,d2) SOURCE KEY(s1,s2) REFERENCES nodes(a,b) DESTINATION KEY(d1,d2) REFERENCES nodes(a,b) LABEL E PROPERTIES(weight))", &c).unwrap();
    let result = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->(b:N) COLUMNS(a.name AS src, b.name AS dst, e.weight AS w)) ORDER BY w", &c).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"src":"A","dst":"B","w":7}),
            json!({"src":"B","dst":"C","w":8})
        ]
    );
    let transformed = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->(b:N) COLUMNS(a.a AS source_id, b.a AS target_id)) ORDER BY source_id, target_id", &c).unwrap();
    assert_eq!(
        transformed.rows,
        vec![
            json!({"source_id":1001,"target_id":1001}),
            json!({"source_id":1001,"target_id":1002})
        ]
    );
    let path = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->(b:N)-[f:E]->(c:N) COLUMNS(a.name AS a, b.name AS b, c.name AS c, e.weight + f.weight AS total))", &c).unwrap();
    assert_eq!(path.rows, vec![json!({"a":"A","b":"B","c":"C","total":15})]);
    let mixed = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->(b:N)<-[f:E]-(c:N) COLUMNS(a.name AS a, c.name AS c)) ORDER BY a", &c).unwrap();
    assert_eq!(
        mixed.rows,
        vec![json!({"a":"A","c":"A"}), json!({"a":"B","c":"B"})]
    );
    let repeated = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->(b:N)<-[e:E]-(c:N) RETURN a.name AS src, c.name AS other, e.weight AS w) ORDER BY w", &c).unwrap();
    assert_eq!(
        repeated.rows,
        vec![
            json!({"src":"A","other":"A","w":7}),
            json!({"src":"B","other":"B","w":8})
        ]
    );
    let cycle = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->(b:N)<-[f:E]-(a:N) COLUMNS(a.name AS origin, b.name AS target, e.weight AS w)) ORDER BY w", &c).unwrap();
    assert_eq!(
        cycle.rows,
        vec![
            json!({"origin":"A","target":"B","w":7}),
            json!({"origin":"B","target":"C","w":8})
        ]
    );
    let optional = e.query("p", "SELECT * FROM GRAPH_TABLE(g OPTIONAL MATCH (a:N)-[e:E]->(b:N) WHERE e.weight > 99 RETURN a.name AS a, b.name AS b)", &c).unwrap();
    assert_eq!(optional.rows, vec![json!({"a":null,"b":null})]);
    let optional = e.query("p", "SELECT * FROM GRAPH_TABLE(g OPTIONAL MATCH (a:N)-[e:E]->(b:N) WHERE e.weight > 7 RETURN a.name AS a, b.name AS b)", &c).unwrap();
    assert_eq!(optional.rows, vec![json!({"a":"B","b":"C"})]);
    let anchored = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N) OPTIONAL MATCH (a)-[e:E]->(b:N) RETURN a.name AS src, b.name AS dst, e.weight AS w) ORDER BY src", &c).unwrap();
    assert_eq!(
        anchored.rows,
        vec![
            json!({"src":"A","dst":"B","w":7}),
            json!({"src":"B","dst":"C","w":8}),
            json!({"src":"C","dst":null,"w":null})
        ]
    );
    let chained = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N) OPTIONAL MATCH (a)-[e:E]->(b:N) OPTIONAL MATCH (b)-[f:E]->(c:N) RETURN a.name AS src, b.name AS middle, c.name AS dst) ORDER BY src", &c).unwrap();
    assert_eq!(
        chained.rows,
        vec![
            json!({"src":"A","middle":"B","dst":"C"}),
            json!({"src":"B","middle":"C","dst":null}),
            json!({"src":"C","middle":null,"dst":null})
        ]
    );
    let anchored = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N WHERE a.a = 1002) OPTIONAL MATCH (a)-[e IS E]->(b) RETURN a.name AS src, b.name AS dst) ORDER BY src", &c).unwrap();
    assert_eq!(anchored.rows, vec![json!({"src":"C","dst":null})]);
    let anchored = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N) OPTIONAL MATCH (a)-[e:E]->(b:N)-[f:E]->(c:N) RETURN a.name AS src, c.name AS dst) ORDER BY src", &c).unwrap();
    assert_eq!(
        anchored.rows,
        vec![
            json!({"src":"A","dst":"C"}),
            json!({"src":"B","dst":null}),
            json!({"src":"C","dst":null})
        ]
    );
    let grouped = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->(b:N) RETURN a.name AS src, COUNT(*) AS n GROUP BY a.name ORDER BY src)", &c).unwrap();
    assert_eq!(
        grouped.rows,
        vec![json!({"src":"A","n":1}), json!({"src":"B","n":1})]
    );
    let partial = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a)-[e IS E]->(b) COLUMNS(a.name AS src, b.name AS dst, e.weight * 2 AS w)) ORDER BY w", &c).unwrap();
    assert_eq!(
        partial.rows,
        vec![
            json!({"src":"A","dst":"B","w":14}),
            json!({"src":"B","dst":"C","w":16})
        ]
    );
    let reverse = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)<-[e:E]-(b:N) COLUMNS(a.name AS src, b.name AS dst, e.weight AS w)) ORDER BY w", &c).unwrap();
    assert_eq!(
        reverse.rows,
        vec![
            json!({"src":"B","dst":"A","w":7}),
            json!({"src":"C","dst":"B","w":8})
        ]
    );
    let filtered = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (a:N)-[e:E]->(b:N) WHERE e.weight > 7 COLUMNS(a.name AS src))", &c).unwrap();
    assert_eq!(filtered.rows, vec![json!({"src":"B"})]);
}

#[test]
fn graph_uses_definition_dataset_and_default_properties() {
    let e = Engine::open(None).unwrap();
    for d in ["d", "other"] {
        e.create_dataset("p", json!({"datasetReference":{"datasetId":d}}))
            .unwrap();
    }
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query(
        "p",
        "CREATE TABLE t AS SELECT 1 AS id, 'correct' AS value",
        &c,
    )
    .unwrap();
    e.query("p", "CREATE PROPERTY GRAPH g NODE TABLES (t KEY(id))", &c)
        .unwrap();
    let other = json!({"defaultDataset":{"datasetId":"other"}});
    e.query(
        "p",
        "CREATE TABLE t AS SELECT 1 AS id, 'wrong' AS value",
        &other,
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT * FROM GRAPH_TABLE(`p.d.g` MATCH (n:t) COLUMNS(n.value AS value))",
            &other,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"value":"correct"})]);
    let r = e
        .query(
            "p",
            "SELECT * FROM GRAPH_TABLE(`p.d.g` MATCH (n) COLUMNS(n.value AS value))",
            &other,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"value":"correct"})]);
}

#[test]
fn heterogeneous_unlabeled_nodes() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query("p", "CREATE TABLE a AS SELECT 1 AS id, 'A' AS name", &c)
        .unwrap();
    e.query("p", "CREATE TABLE b AS SELECT 2 AS id, 20 AS score", &c)
        .unwrap();
    e.query(
        "p",
        "CREATE PROPERTY GRAPH g NODE TABLES (a KEY(id) LABEL First PROPERTIES(id, name) LABEL Other PROPERTIES(123 AS extra), b KEY(id))",
        &c,
    )
    .unwrap();
    let r = e.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (n) COLUMNS(n.id AS id, n.name AS name, n.score AS score)) ORDER BY id", &c).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"id":1,"name":"A","score":null}),
            json!({"id":2,"name":null,"score":20})
        ]
    );
    let r = e
        .query(
            "p",
            "SELECT * FROM GRAPH_TABLE(g MATCH (n IS First) COLUMNS(n.id AS id, n.score AS score, n.extra AS extra))",
            &c,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"id":1,"score":null,"extra":123})]);
    let r = e
        .query(
            "p",
            "SELECT * FROM GRAPH_TABLE(g MATCH (n IS First) COLUMNS(n.*))",
            &c,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"id":1,"name":"A","extra":123})]);
}

#[test]
fn standalone_edges_expand_endpoints_and_skip_nulls() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query("p", "CREATE TABLE nodes AS SELECT 1 AS id, 'a' AS kind UNION ALL SELECT 2,'a' UNION ALL SELECT 3,'b'", &c).unwrap();
    e.query("p", "CREATE TABLE edges AS SELECT 1 AS id, 'a' AS src, 'b' AS dst, 5 AS weight UNION ALL SELECT 2,NULL,'b',9", &c).unwrap();
    e.query("p", "CREATE PROPERTY GRAPH g NODE TABLES (nodes KEY(id)) EDGE TABLES (edges KEY(id) SOURCE KEY(src) REFERENCES nodes(kind) DESTINATION KEY(dst) REFERENCES nodes(kind) LABEL Link PROPERTIES(weight))", &c).unwrap();
    let r = e
        .query(
            "p",
            "SELECT * FROM GRAPH_TABLE(g MATCH -[e IS Link WHERE e.weight > 1]-> COLUMNS(e.*))",
            &c,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"weight":5}), json!({"weight":5})]);
    let r = e
        .query(
            "p",
            "SELECT count(*) AS c FROM GRAPH_TABLE(g MATCH -[e]-> COLUMNS(1 AS n))",
            &c,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"c":2})]);
    assert!(
        e.query(
            "p",
            "SELECT * FROM GRAPH_TABLE(g MATCH -[e]-> COLUMNS(TO_JSON(e) AS value))",
            &c
        )
        .is_err()
    );
}

#[test]
fn empty_node_properties_allow_constant_projection() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query("p", "CREATE TABLE t AS SELECT 1 AS id", &c)
        .unwrap();
    e.query(
        "p",
        "CREATE PROPERTY GRAPH g NODE TABLES (t KEY(id) NO PROPERTIES)",
        &c,
    )
    .unwrap();
    let r = e
        .query(
            "p",
            "SELECT * FROM GRAPH_TABLE(g MATCH (n:t) COLUMNS(42 AS x))",
            &c,
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"x":42})]);
}

#[test]
fn graph_literals_and_aliases_do_not_reference_elements() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let c = json!({"defaultDataset":{"datasetId":"d"}});
    e.query(
        "p",
        "CREATE TABLE person AS SELECT 1 AS id, 'n' AS name",
        &c,
    )
    .unwrap();
    e.query(
        "p",
        "CREATE PROPERTY GRAPH g NODE TABLES (person KEY(id) LABEL Human PROPERTIES(id, name))",
        &c,
    )
    .unwrap();
    for sql in [
        "GRAPH g MATCH (n:Human) RETURN 'n' AS value",
        "GRAPH g MATCH (n:Human) RETURN \"n\" AS value",
        "GRAPH g MATCH (n:Human WHERE n.name='n') RETURN n.name AS n",
    ] {
        let result = e.query("p", sql, &c).unwrap();
        assert_eq!(
            result.rows,
            if sql.ends_with("AS n") {
                vec![json!({"n":"n"})]
            } else {
                vec![json!({"value":"n"})]
            }
        );
    }
    assert!(
        e.query(
            "p",
            "GRAPH g MATCH (n:Human) RETURN TO_JSON(`n`) AS value",
            &c
        )
        .is_err()
    );
}
