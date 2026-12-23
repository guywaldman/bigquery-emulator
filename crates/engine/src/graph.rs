use super::*;
use duckdb::params;

#[derive(Clone, Debug)]
pub(super) struct Graph {
    pub nodes: Vec<Element>,
    pub edges: Vec<Element>,
}
#[derive(Clone, Debug)]
pub(super) struct Element {
    pub table: String,
    pub alias: String,
    pub keys: Vec<String>,
    pub labels: Vec<Label>,
    pub dynamic_label: Option<String>,
    pub dynamic_label_array: bool,
    pub dynamic_properties: Option<String>,
    pub source: Option<Endpoint>,
    pub destination: Option<Endpoint>,
}
#[derive(Clone, Debug)]
pub(super) struct Label {
    pub name: String,
    pub properties: Vec<Property>,
}
#[derive(Clone, Debug)]
pub(super) struct Property {
    pub name: String,
    pub expression: String,
}
#[derive(Clone, Debug)]
pub(super) struct Endpoint {
    pub keys: Vec<String>,
    pub node: String,
    pub node_keys: Vec<String>,
}

fn invalid() -> Error {
    Error::InvalidQuery("Invalid property graph definition".into())
}

struct Parser<'a> {
    sql: &'a str,
    tokens: Vec<lex::Token>,
    pos: usize,
}
impl<'a> Parser<'a> {
    fn new(sql: &'a str) -> Self {
        Self {
            sql,
            tokens: lex::tokens(sql, true),
            pos: 0,
        }
    }
    fn is(&self, word: &str) -> bool {
        self.tokens.get(self.pos).is_some_and(|t| t.keyword(word))
    }
    fn eat(&mut self, word: &str) -> bool {
        if self.is(word) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, word: &str) -> Result<()> {
        if self.eat(word) {
            Ok(())
        } else {
            Err(invalid())
        }
    }
    fn name(&mut self) -> Result<String> {
        let t = self.tokens.get(self.pos).ok_or_else(invalid)?;
        if t.text.is_empty()
            || t.quoted && self.sql.as_bytes()[t.start] != b'`'
            || (!t.quoted
                && !t
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_'))
        {
            return Err(invalid());
        }
        self.pos += 1;
        Ok(t.text.clone())
    }
    fn path(&mut self) -> Result<String> {
        let mut path = self.name()?;
        while self.eat(".") {
            path.push('.');
            path.push_str(&self.name()?);
        }
        Ok(path)
    }
    fn names(&mut self) -> Result<Vec<String>> {
        self.expect("(")?;
        let mut names = vec![self.name()?];
        while self.eat(",") {
            names.push(self.name()?);
        }
        self.expect(")")?;
        Ok(names)
    }
    fn endpoint(&mut self) -> Result<Endpoint> {
        self.expect("KEY")?;
        let keys = self.names()?;
        self.expect("REFERENCES")?;
        let node = self.name()?;
        let node_keys = if self.is("(") {
            self.names()?
        } else {
            Vec::new()
        };
        if !node_keys.is_empty() && keys.len() != node_keys.len() {
            return Err(invalid());
        }
        Ok(Endpoint {
            keys,
            node,
            node_keys,
        })
    }
    fn properties(&mut self) -> Result<Vec<Property>> {
        if self.eat("ALL") {
            self.expect("COLUMNS")?;
            return Ok(vec![Property {
                name: "*".into(),
                expression: "*".into(),
            }]);
        }
        self.expect("(")?;
        let mut props = Vec::new();
        while !self.is(")") {
            let start = self.pos;
            let mut depth = 0usize;
            while self.pos < self.tokens.len() {
                if depth == 0 && (self.is(",") || self.is(")")) {
                    break;
                }
                if self.is("(") {
                    depth += 1;
                }
                if self.is(")") {
                    depth = depth.checked_sub(1).ok_or_else(invalid)?;
                }
                self.pos += 1;
            }
            if start == self.pos || depth != 0 {
                return Err(invalid());
            }
            let end = self.pos;
            let alias = (start..end).rev().find(|&i| {
                !self.tokens[i].quoted && self.tokens[i].text.eq_ignore_ascii_case("AS")
            });
            let (name, expression) = if let Some(i) = alias {
                if i + 2 != end || i == start {
                    return Err(invalid());
                }
                (
                    self.tokens[i + 1].text.clone(),
                    self.sql[self.tokens[start].start..self.tokens[i].start]
                        .trim()
                        .to_owned(),
                )
            } else {
                if end != start + 1 {
                    return Err(invalid());
                }
                (
                    self.tokens[start].text.clone(),
                    self.sql[self.tokens[start].start..self.tokens[start].end].to_owned(),
                )
            };
            if props
                .iter()
                .any(|p: &Property| p.name.eq_ignore_ascii_case(&name))
            {
                return Err(invalid());
            }
            props.push(Property { name, expression });
            if !self.eat(",") || self.is(")") {
                break;
            }
        }
        self.expect(")")?;
        Ok(props)
    }
    fn elements(&mut self, edge: bool) -> Result<Vec<Element>> {
        self.expect("(")?;
        let mut elements = Vec::new();
        loop {
            let table = self.path()?;
            let alias = if self.eat("AS") {
                self.name()?
            } else {
                table.rsplit('.').next().unwrap().to_owned()
            };
            let keys = if self.eat("KEY") {
                self.names()?
            } else {
                Vec::new()
            };
            let mut source = None;
            let mut destination = None;
            let mut labels = Vec::new();
            let mut dynamic_label = None;
            let mut dynamic_properties = None;
            loop {
                if self.eat("SOURCE") {
                    if source.is_some() {
                        return Err(invalid());
                    }
                    source = Some(self.endpoint()?);
                } else if self.eat("DESTINATION") {
                    if destination.is_some() {
                        return Err(invalid());
                    }
                    destination = Some(self.endpoint()?);
                } else if self.eat("DEFAULT") {
                    self.expect("LABEL")?;
                    let properties = if self.eat("PROPERTIES") {
                        self.properties()?
                    } else {
                        vec![Property {
                            name: "*".into(),
                            expression: "*".into(),
                        }]
                    };
                    labels.push(Label {
                        name: alias.clone(),
                        properties,
                    });
                } else if self.eat("LABEL") {
                    let name = self.name()?;
                    let properties = if self.eat("PROPERTIES") {
                        self.properties()?
                    } else {
                        vec![Property {
                            name: "*".into(),
                            expression: "*".into(),
                        }]
                    };
                    labels.push(Label { name, properties });
                } else if self.eat("PROPERTIES") {
                    let properties = self.properties()?;
                    labels.push(Label {
                        name: alias.clone(),
                        properties,
                    });
                } else if self.eat("NO") {
                    self.expect("PROPERTIES")?;
                    labels.push(Label {
                        name: alias.clone(),
                        properties: Vec::new(),
                    });
                } else if self.eat("DYNAMIC") {
                    let target = if self.eat("LABEL") {
                        &mut dynamic_label
                    } else if self.eat("PROPERTIES") {
                        &mut dynamic_properties
                    } else {
                        return Err(invalid());
                    };
                    let values = self.names()?;
                    if target.is_some() || values.len() != 1 {
                        return Err(invalid());
                    }
                    *target = values.into_iter().next();
                } else {
                    break;
                }
            }
            if edge && (source.is_none() || destination.is_none())
                || !edge && (source.is_some() || destination.is_some())
            {
                return Err(invalid());
            }
            if elements
                .iter()
                .any(|e: &Element| e.alias.eq_ignore_ascii_case(&alias))
            {
                return Err(invalid());
            }
            elements.push(Element {
                table,
                alias,
                keys,
                labels,
                dynamic_label,
                dynamic_label_array: false,
                dynamic_properties,
                source,
                destination,
            });
            if !self.eat(",") || self.is(")") {
                break;
            }
        }
        self.expect(")")?;
        Ok(elements)
    }
    fn graph(&mut self) -> Result<Graph> {
        self.expect("NODE")?;
        self.expect("TABLES")?;
        let nodes = self.elements(false)?;
        let edges = if self.eat("EDGE") {
            self.expect("TABLES")?;
            self.elements(true)?
        } else {
            Vec::new()
        };
        self.eat(";");
        if self.pos != self.tokens.len() {
            return Err(invalid());
        }
        Ok(Graph { nodes, edges })
    }
}

fn resolve(engine: &Engine, project: &str, dataset: &str, mut graph: Graph) -> Result<Graph> {
    let mut columns = std::collections::HashMap::new();
    for e in graph.nodes.iter_mut().chain(graph.edges.iter_mut()) {
        let parts: Vec<_> = e.table.split('.').collect();
        let (p, d, t) = match parts.as_slice() {
            [t] => (project, dataset, *t),
            [d, t] => (project, *d, *t),
            [p, d, t] => (*p, *d, *t),
            _ => return Err(invalid()),
        };
        let actual: Option<String> = engine.lock()?.query_row(
            "SELECT table_name FROM information_schema.tables WHERE table_schema=? AND lower(table_name)=lower(?) LIMIT 1",
            params![ns(p, d), t], |r| r.get(0)
        ).ok();
        let t = actual.as_deref().unwrap_or(t);
        let table = engine.get_table(p, d, t)?;
        let fields = table["schema"]["fields"].as_array().ok_or_else(invalid)?;
        let has = |name: &str| {
            fields.iter().any(|f| {
                f["name"]
                    .as_str()
                    .is_some_and(|v| v.eq_ignore_ascii_case(name))
            })
        };
        if e.keys.iter().any(|k| !has(k))
            || e.source
                .iter()
                .chain(e.destination.iter())
                .flat_map(|x| &x.keys)
                .any(|k| !has(k))
        {
            return Err(invalid());
        }
        if let Some(name) = &e.dynamic_label {
            let field = fields
                .iter()
                .find(|field| {
                    field["name"]
                        .as_str()
                        .is_some_and(|v| v.eq_ignore_ascii_case(name))
                })
                .ok_or_else(invalid)?;
            if field["type"]
                .as_str()
                .is_none_or(|t| !t.eq_ignore_ascii_case("STRING"))
            {
                return Err(invalid());
            }
            e.dynamic_label_array = field["mode"]
                .as_str()
                .is_some_and(|m| m.eq_ignore_ascii_case("REPEATED"));
        }
        if let Some(name) = &e.dynamic_properties {
            let field = fields
                .iter()
                .find(|field| {
                    field["name"]
                        .as_str()
                        .is_some_and(|v| v.eq_ignore_ascii_case(name))
                })
                .ok_or_else(invalid)?;
            if field["type"]
                .as_str()
                .is_none_or(|t| !t.eq_ignore_ascii_case("JSON"))
                || field["mode"]
                    .as_str()
                    .is_some_and(|m| m.eq_ignore_ascii_case("REPEATED"))
            {
                return Err(invalid());
            }
        }
        let all_properties = || {
            fields
                .iter()
                .filter_map(|f| f["name"].as_str())
                .map(|name| Property {
                    name: name.to_owned(),
                    expression: format!("`{}`", name.replace('`', "``")),
                })
                .collect()
        };
        if e.labels.is_empty() {
            e.labels.push(Label {
                name: e.alias.clone(),
                properties: all_properties(),
            });
        }
        for label in &mut e.labels {
            if label.properties.len() == 1 && label.properties[0].name == "*" {
                label.properties = all_properties();
            }
        }
        if columns
            .insert(
                e.alias.to_ascii_lowercase(),
                fields
                    .iter()
                    .filter_map(|f| {
                        Some((
                            f["name"].as_str()?.to_owned(),
                            f["type"].as_str()?.to_owned(),
                        ))
                    })
                    .collect::<Vec<_>>(),
            )
            .is_some()
        {
            return Err(invalid());
        }
        e.table = format!("`{}`", format!("{p}.{d}.{t}").replace('`', "``"));
    }
    for edge in &mut graph.edges {
        for endpoint in edge.source.iter_mut().chain(edge.destination.iter_mut()) {
            let node = graph
                .nodes
                .iter()
                .find(|n| n.alias.eq_ignore_ascii_case(&endpoint.node))
                .ok_or_else(invalid)?;
            if endpoint.node_keys.is_empty() {
                endpoint.node_keys = node.keys.clone();
            }
            if endpoint.keys.len() != endpoint.node_keys.len() || endpoint.keys.is_empty() {
                return Err(invalid());
            }
            let fields = columns
                .get(&node.alias.to_ascii_lowercase())
                .ok_or_else(invalid)?;
            let edge_fields = columns
                .get(&edge.alias.to_ascii_lowercase())
                .ok_or_else(invalid)?;
            for (source, target) in endpoint.keys.iter().zip(&endpoint.node_keys) {
                let source_type = edge_fields
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(source))
                    .map(|(_, ty)| ty)
                    .ok_or_else(invalid)?;
                let target_type = fields
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(target))
                    .map(|(_, ty)| ty)
                    .ok_or_else(invalid)?;
                if !source_type.eq_ignore_ascii_case(target_type) {
                    return Err(invalid());
                }
            }
        }
    }
    Ok(graph)
}

fn graph_name<'a>(
    tokens: &'a [lex::Token],
    index: usize,
    project: &'a str,
    default: Option<&'a str>,
) -> Result<((&'a str, &'a str, &'a str), usize)> {
    lex::table_reference(tokens, index, project, default).ok_or_else(invalid)
}

pub(super) fn execute(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    sql: &str,
) -> Result<bool> {
    let mut p = Parser::new(sql);
    let create = p.eat("CREATE");
    let drop = !create && p.eat("DROP");
    if !create && !drop {
        return Ok(false);
    }
    let replace = create && p.eat("OR") && {
        p.expect("REPLACE")?;
        true
    };
    if !p.eat("PROPERTY") {
        return Ok(false);
    }
    p.expect("GRAPH")?;
    let conditional = if p.eat("IF") {
        if create {
            p.expect("NOT")?;
        }
        p.expect("EXISTS")?;
        true
    } else {
        false
    };
    if replace && conditional {
        return Err(invalid());
    }
    let ((pr, ds, name), end) = graph_name(&p.tokens, p.pos, project, default)?;
    let (pr, ds, name) = (pr.to_owned(), ds.to_owned(), name.to_owned());
    p.pos = end;
    if create {
        let graph = p.graph()?;
        let exists: bool = engine.lock()?.query_row("SELECT EXISTS(SELECT 1 FROM bq_property_graphs WHERE project=? AND dataset=? AND lower(name)=lower(?))", params![pr, ds, name], |r| r.get(0))?;
        if exists && !replace {
            if conditional {
                return Ok(true);
            }
            return Err(Error::Conflict(format!(
                "Already Exists: Property graph {pr}:{ds}.{name}"
            )));
        }
        engine.get_dataset(&pr, &ds)?;
        let graph = resolve(engine, &pr, &ds, graph)?;
        for element in graph.nodes.iter().chain(&graph.edges) {
            let expressions: Vec<_> = element
                .labels
                .iter()
                .flat_map(|label| &label.properties)
                .map(|p| format!("({})", p.expression))
                .collect();
            if !expressions.is_empty() {
                let query = format!(
                    "SELECT {} FROM {} LIMIT 0",
                    expressions.join(", "),
                    element.table
                );
                engine.query(&pr, &query, &json!({"defaultDataset":{"datasetId":ds}}))?;
            }
        }
        let db = engine.lock()?;
        if replace && exists {
            db.execute("UPDATE bq_property_graphs SET definition=? WHERE project=? AND dataset=? AND lower(name)=lower(?)", params![sql, pr, ds, name])?;
        } else {
            db.execute(
                "INSERT INTO bq_property_graphs VALUES (?, ?, ?, ?)",
                params![pr, ds, name, sql],
            )?;
        }
    } else {
        p.eat(";");
        if p.pos != p.tokens.len() {
            return Err(invalid());
        }
        let db = engine.lock()?;
        let count = db.execute(
            "DELETE FROM bq_property_graphs WHERE project=? AND dataset=? AND lower(name)=lower(?)",
            params![pr, ds, name],
        )?;
        if count == 0 && !conditional {
            return Err(Error::NotFound(format!(
                "Not found: Property graph {pr}:{ds}.{name}"
            )));
        }
    }
    Ok(true)
}

pub(super) fn lookup(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    name: &str,
) -> Result<Graph> {
    let tokens = lex::tokens(name, true);
    let ((pr, ds, graph), end) = graph_name(&tokens, 0, project, default)?;
    if end != tokens.len() {
        return Err(invalid());
    }
    let sql: String = engine.lock()?.query_row("SELECT definition FROM bq_property_graphs WHERE project=? AND dataset=? AND lower(name)=lower(?)", params![pr, ds, graph], |r| r.get(0)).map_err(|_| Error::NotFound(format!("Not found: Property graph {pr}:{ds}.{graph}")))?;
    let mut parser = Parser::new(&sql);
    parser.expect("CREATE")?;
    if parser.eat("OR") {
        parser.expect("REPLACE")?;
    }
    parser.expect("PROPERTY")?;
    parser.expect("GRAPH")?;
    if parser.eat("IF") {
        parser.expect("NOT")?;
        parser.expect("EXISTS")?;
    }
    parser.pos = graph_name(&parser.tokens, parser.pos, pr, Some(ds))?.1;
    let graph = parser.graph()?;
    resolve(engine, pr, ds, graph)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_lifecycle_and_schema_validation() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"other"}}))
            .unwrap();
        let cfg = json!({"defaultDataset":{"datasetId":"d"}});
        for sql in [
            "CREATE TABLE Person AS SELECT 1 AS id, 'Ada' AS name",
            "CREATE TABLE Knows AS SELECT 1 AS id, 1 AS src, 1 AS dst",
        ] {
            engine.query("p", sql, &cfg).unwrap();
        }
        let ddl = "CREATE PROPERTY GRAPH g NODE TABLES (Person KEY(id) LABEL Human PROPERTIES(id + 1 AS code, name)) EDGE TABLES (Knows KEY(id) SOURCE KEY(src) REFERENCES Person(id) DESTINATION KEY(dst) REFERENCES Person(id) LABEL Knows)";
        engine.query("p", ddl, &cfg).unwrap();
        let graph = lookup(&engine, "p", Some("d"), "g").unwrap();
        assert_eq!(graph.nodes[0].labels[0].properties[0].expression, "id + 1");
        assert_eq!(graph.edges[0].source.as_ref().unwrap().node_keys, ["id"]);
        assert_eq!(graph.edges[0].labels[0].properties.len(), 3);
        assert!(lookup(&engine, "p", Some("other"), "g").is_err());
        assert!(engine.query("p", ddl, &cfg).is_err());
        engine
            .query(
                "p",
                "CREATE PROPERTY GRAPH IF NOT EXISTS g NODE TABLES (missing KEY(id))",
                &cfg,
            )
            .unwrap();
        assert!(
            engine
                .query(
                    "p",
                    "CREATE OR REPLACE PROPERTY GRAPH g NODE TABLES (missing KEY(id))",
                    &cfg
                )
                .is_err()
        );
        assert_eq!(lookup(&engine, "p", Some("d"), "g").unwrap().edges.len(), 1);
        assert!(
            engine
                .query(
                    "p",
                    "CREATE PROPERTY GRAPH bad NODE TABLES (Person KEY(missing))",
                    &cfg
                )
                .is_err()
        );
        assert!(engine.query("p", "CREATE PROPERTY GRAPH bad NODE TABLES (Person KEY(id)) EDGE TABLES (Knows KEY(id) SOURCE KEY(src) REFERENCES Missing(id) DESTINATION KEY(dst) REFERENCES Person(id))", &cfg).is_err());
        assert!(
            engine
                .query(
                    "p",
                    "CREATE PROPERTY GRAPH bad NODE TABLES (Person KEY(id) PROPERTIES(missing))",
                    &cfg
                )
                .is_err()
        );
        assert!(engine.query("p", "CREATE PROPERTY GRAPH bad NODE TABLES (Person KEY(id)) EDGE TABLES (Knows KEY(id) SOURCE KEY(src) REFERENCES Person(name) DESTINATION KEY(dst) REFERENCES Person(id))", &cfg).is_err());
        assert!(
            engine
                .query(
                    "p",
                    "CREATE PROPERTY GRAPH missing.g NODE TABLES (d.Person KEY(id))",
                    &cfg
                )
                .is_err()
        );
        engine
            .query(
                "p",
                "CREATE PROPERTY GRAPH empty_props NODE TABLES (Person KEY(id) NO PROPERTIES)",
                &cfg,
            )
            .unwrap();
        assert!(
            lookup(&engine, "p", Some("d"), "empty_props")
                .unwrap()
                .nodes[0]
                .labels[0]
                .properties
                .is_empty()
        );
        engine.query("p", "CREATE PROPERTY GRAPH all_props NODE TABLES (Person KEY(id) DEFAULT LABEL PROPERTIES ALL COLUMNS)", &cfg).unwrap();
        assert_eq!(
            lookup(&engine, "p", Some("d"), "all_props").unwrap().nodes[0].labels[0]
                .properties
                .len(),
            2
        );
        engine
            .query(
                "p",
                "CREATE OR REPLACE PROPERTY GRAPH g NODE TABLES (Person KEY(id))",
                &cfg,
            )
            .unwrap();
        assert!(
            lookup(&engine, "p", Some("d"), "g")
                .unwrap()
                .edges
                .is_empty()
        );
        engine.query("p", "DROP PROPERTY GRAPH g", &cfg).unwrap();
        assert!(lookup(&engine, "p", Some("d"), "g").is_err());
        engine
            .query("p", "DROP PROPERTY GRAPH IF EXISTS g", &cfg)
            .unwrap();
    }

    #[test]
    fn graph_survives_reopen() {
        let path = std::env::temp_dir().join(format!(
            "bq-graph-{}-{}.duckdb",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let engine = Engine::open(Some(&path)).unwrap();
            engine
                .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
                .unwrap();
            let cfg = json!({"defaultDataset":{"datasetId":"d"}});
            engine
                .query("p", "CREATE TABLE person AS SELECT 1 AS id", &cfg)
                .unwrap();
            engine.query("p", "CREATE PROPERTY GRAPH `p.d.g` NODE TABLES (person KEY(id) LABEL Human PROPERTIES('person' AS kind, id))", &cfg).unwrap();
        }
        {
            let engine = Engine::open(Some(&path)).unwrap();
            let graph = lookup(&engine, "p", Some("d"), "g").unwrap();
            assert_eq!(graph.nodes[0].table, "`p.d.person`");
            assert_eq!(
                graph.nodes[0].labels[0].properties[0].expression,
                "'person'"
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn ctas_timestamp_alias_is_preserved() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let cfg = json!({"defaultDataset":{"datasetId":"d"}});
        engine.query("p", "CREATE TABLE login AS (SELECT 1 AS id, TIMESTAMP '2023-01-01 00:00:00 UTC' AS timestamp) UNION ALL (SELECT 2 AS id, TIMESTAMP '2023-01-04 00:00:00 UTC' AS timestamp)", &cfg).unwrap();
        let schema = engine.get_table("p", "d", "login").unwrap();
        assert_eq!(schema["schema"]["fields"][1]["name"], "timestamp");
        engine
            .query(
                "p",
                "CREATE PROPERTY GRAPH g NODE TABLES (Login KEY(timestamp))",
                &cfg,
            )
            .unwrap();
        let result = engine
            .query(
                "p",
                "SELECT CAST('2023-01-01 00:00:00+00' AS TIMESTAMP) AS t",
                &cfg,
            )
            .unwrap();
        assert_eq!(result.schema["fields"][0]["type"], "TIMESTAMP");
        let result = engine
            .query("p", "SELECT * FROM (SELECT 1 AS timestamp)", &cfg)
            .unwrap();
        assert_eq!(result.schema["fields"][0]["name"], "timestamp");
        assert_eq!(result.rows, vec![json!({"timestamp":1})]);
        let result = engine
            .query(
                "p",
                "SELECT SAFE_CAST('2023-01-01 00:00:00+00' AS TIMESTAMP) AS t",
                &cfg,
            )
            .unwrap();
        assert_eq!(result.schema["fields"][0]["type"], "TIMESTAMP");
    }
}
