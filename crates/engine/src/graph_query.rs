use crate::{Engine, Error, Result, graph, lex};

fn invalid() -> Error {
    Error::InvalidQuery("unsupported graph query pattern".into())
}

fn uses_metadata(tokens: &[lex::Token]) -> bool {
    tokens.iter().any(|t| {
        [
            "LABELED",
            "LABELS",
            "PROPERTY_NAMES",
            "PROPERTY_EXISTS",
            "ELEMENT_DEFINITION_NAME",
            "ELEMENT_ID",
        ]
        .iter()
        .any(|w| t.keyword(w))
    })
}

fn metadata(element: &graph::Element) -> Vec<String> {
    let string = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let ident = |s: &str| format!("`{}`", s.replace('`', "\\`"));
    let labels = element
        .labels
        .iter()
        .map(|l| string(&l.name))
        .collect::<Vec<_>>()
        .join(",");
    let dynamic = element
        .dynamic_label
        .as_ref()
        .map(|name| {
            let name = ident(name);
            if element.dynamic_label_array {
                format!("IFNULL({name}, [])")
            } else {
                format!("IF({name} IS NULL OR {name} = '', [], [{name}])")
            }
        })
        .unwrap_or_else(|| "[]".into());
    let mut properties = Vec::<String>::new();
    for property in element.labels.iter().flat_map(|l| &l.properties) {
        if !properties
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&property.name))
        {
            properties.push(property.name.clone());
        }
    }
    let properties = properties
        .iter()
        .map(|p| string(p))
        .collect::<Vec<_>>()
        .join(",");
    let dynamic_properties = element
        .dynamic_properties
        .as_ref()
        .map(|name| format!("IFNULL(JSON_KEYS({}), [])", ident(name)))
        .unwrap_or_else(|| "[]".into());
    let mut fields = vec![
        format!(
            "ARRAY(SELECT x FROM (SELECT DISTINCT x FROM UNNEST(ARRAY_CONCAT([{labels}], {dynamic})) AS x WHERE x IS NOT NULL AND x != '') ORDER BY LOWER(x), x) AS __bq_graph_labels"
        ),
        format!(
            "ARRAY(SELECT DISTINCT x FROM UNNEST(ARRAY_CONCAT([{properties}], {dynamic_properties})) AS x ORDER BY x) AS __bq_graph_properties"
        ),
        format!("{} AS __bq_graph_definition", string(&element.alias)),
    ];
    if !element.keys.is_empty() {
        let keys = element
            .keys
            .iter()
            .enumerate()
            .map(|(i, key)| format!("{} AS k{i}", ident(key)))
            .collect::<Vec<_>>()
            .join(", ");
        fields.push(format!(
            "CONCAT({}, TO_JSON_STRING(STRUCT({keys}))) AS __bq_graph_identity",
            string(&format!("{}:", element.alias))
        ));
    }
    fields
}

fn element_expressions(expression: &str, variables: &[&str]) -> String {
    let tokens = lex::tokens(expression, true);
    let is_variable = |t: &lex::Token| variables.iter().any(|v| t.text.eq_ignore_ascii_case(v));
    let ident = |s: &str| format!("`{}`", s.replace('`', "\\`"));
    let mut changes = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let t = &tokens[i];
        if is_variable(t) && tokens.get(i + 1).is_some_and(|t| t.keyword("IS")) {
            let negated = tokens.get(i + 2).is_some_and(|t| t.keyword("NOT"));
            let label = i + if negated { 4 } else { 3 };
            if tokens
                .get(label.wrapping_sub(1))
                .is_some_and(|t| t.keyword("LABELED"))
                && let Some(name) = tokens.get(label)
            {
                let field = format!("{}.__bq_graph_labels", ident(&t.text));
                let name = name.text.replace('\'', "''");
                changes.push((t.start, name_end(&tokens, label), format!("CASE WHEN {field} IS NULL THEN NULL ELSE {}EXISTS(SELECT 1 FROM UNNEST({field}) AS __bq_label WHERE LOWER(__bq_label) = LOWER('{name}')) END", if negated { "NOT " } else { "" })));
                i = label + 1;
                continue;
            }
        }
        if [
            "LABELS",
            "PROPERTY_NAMES",
            "ELEMENT_DEFINITION_NAME",
            "PROPERTY_EXISTS",
            "ELEMENT_ID",
        ]
        .iter()
        .any(|name| t.keyword(name))
            && tokens.get(i + 1).is_some_and(|t| t.keyword("("))
            && tokens.get(i + 2).is_some_and(is_variable)
        {
            let variable = ident(&tokens[i + 2].text);
            let (end, value) = if t.keyword("PROPERTY_EXISTS") {
                let Some(name) = tokens.get(i + 4) else {
                    i += 1;
                    continue;
                };
                if !tokens.get(i + 3).is_some_and(|t| t.keyword(","))
                    || !tokens.get(i + 5).is_some_and(|t| t.keyword(")"))
                {
                    i += 1;
                    continue;
                }
                let field = format!("{variable}.__bq_graph_properties");
                let name = name.text.replace('\'', "''");
                (
                    i + 5,
                    format!(
                        "CASE WHEN {field} IS NULL THEN NULL ELSE EXISTS(SELECT 1 FROM UNNEST({field}) AS __bq_property WHERE LOWER(__bq_property) = LOWER('{name}')) END"
                    ),
                )
            } else {
                if !tokens.get(i + 3).is_some_and(|t| t.keyword(")")) {
                    i += 1;
                    continue;
                }
                (
                    i + 3,
                    format!(
                        "{variable}.{}",
                        if t.keyword("LABELS") {
                            "__bq_graph_labels"
                        } else if t.keyword("PROPERTY_NAMES") {
                            "__bq_graph_properties"
                        } else if t.keyword("ELEMENT_ID") {
                            "__bq_graph_identity"
                        } else {
                            "__bq_graph_definition"
                        }
                    ),
                )
            };
            changes.push((t.start, tokens[end].end, value));
            i = end + 1;
            continue;
        }
        i += 1;
    }
    let mut result = expression.to_owned();
    for (start, end, value) in changes.into_iter().rev() {
        result.replace_range(start..end, &value);
    }
    result
}

fn name_end(tokens: &[lex::Token], index: usize) -> usize {
    tokens[index].end
}

fn has_element_value(expression: &str, variables: &[&str]) -> bool {
    let tokens = lex::tokens(expression, true);
    tokens.iter().enumerate().any(|(i, token)| {
        !matches!(expression.as_bytes().get(token.start), Some(b'\'' | b'"'))
            && variables.iter().any(|v| token.text.eq_ignore_ascii_case(v))
            && !tokens
                .get(i.wrapping_sub(1))
                .is_some_and(|t| t.text == "." || t.keyword("AS"))
            && !tokens.get(i + 1).is_some_and(|t| t.text == ".")
    })
}

fn selection<'a>(
    sql: &'a str,
    tokens: &[lex::Token],
    pos: usize,
    close: usize,
) -> Result<(&'a str, &'a str)> {
    if tokens.get(pos).is_some_and(|t| t.keyword("COLUMNS")) {
        if !tokens
            .get(pos + 1)
            .is_some_and(|t| !t.quoted && t.text == "(")
            || !tokens
                .get(close - 1)
                .is_some_and(|t| !t.quoted && t.text == ")")
        {
            return Err(invalid());
        }
        return Ok((&sql[tokens[pos + 1].end..tokens[close - 1].start], ""));
    }
    if !tokens.get(pos).is_some_and(|t| t.keyword("RETURN")) {
        return Err(invalid());
    }
    let mut nesting = 0usize;
    let mut suffix = close;
    for (i, t) in tokens.iter().enumerate().take(close).skip(pos + 1) {
        if nesting == 0
            && (t.keyword("GROUP")
                || t.keyword("HAVING")
                || t.keyword("ORDER")
                || t.keyword("LIMIT"))
        {
            suffix = i;
            break;
        }
        if !t.quoted && t.text == "(" {
            nesting += 1;
        }
        if !t.quoted && t.text == ")" {
            nesting = nesting.checked_sub(1).ok_or_else(invalid)?;
        }
    }
    Ok((
        &sql[tokens[pos].end..tokens[suffix].start],
        if suffix == close {
            ""
        } else {
            &sql[tokens[suffix].start..tokens[close].start]
        },
    ))
}

struct PatternReader<'a> {
    tokens: &'a [lex::Token],
    pos: usize,
}
impl<'a> PatternReader<'a> {
    fn eat(&mut self, expected: &str) -> bool {
        if self
            .tokens
            .get(self.pos)
            .is_some_and(|t| t.keyword(expected))
        {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, expected: &str) -> Result<()> {
        if self.eat(expected) {
            Ok(())
        } else {
            Err(invalid())
        }
    }
    fn name(&mut self) -> Result<&'a str> {
        let token = self.tokens.get(self.pos).ok_or_else(invalid)?;
        if !token.quoted
            && !token
                .text
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            return Err(invalid());
        }
        self.pos += 1;
        Ok(&token.text)
    }
    fn label(&mut self) -> Result<Option<&'a str>> {
        if self.eat(":") || self.eat("IS") {
            Ok(Some(self.name()?))
        } else {
            Ok(None)
        }
    }
}

struct GraphRewriter<'a> {
    sql: &'a str,
    tokens: &'a [lex::Token],
    start: usize,
    close: usize,
    graph: &'a graph::Graph,
}

pub(super) fn rewrite(
    engine: &Engine,
    project: &str,
    dataset: Option<&str>,
    sql: &str,
) -> Result<Option<String>> {
    let tokens = lex::tokens(sql, true);
    let Some(start) = tokens.iter().enumerate().find_map(|(i, t)| {
        (t.keyword("GRAPH_TABLE")
            && tokens
                .get(i + 1)
                .is_some_and(|n| !n.quoted && n.text == "(")
            && i > 0
            && (tokens[i - 1].keyword("FROM")
                || tokens[i - 1].keyword("JOIN")
                || tokens[i - 1].text == ","))
            .then_some(i)
    }) else {
        return Ok(None);
    };
    if !tokens.get(start + 1).is_some_and(|t| t.text == "(") {
        return Err(invalid());
    }
    let close = lex::closing_parenthesis(&tokens, start + 1).ok_or_else(invalid)?;
    let match_i = (start + 2..close)
        .find(|&i| tokens[i].keyword("MATCH"))
        .ok_or_else(invalid)?;
    if match_i <= start + 2 {
        return Err(invalid());
    }
    let optional = match_i > start + 2 && tokens[match_i - 1].keyword("OPTIONAL");
    let name_end = if optional { match_i - 1 } else { match_i };
    if name_end <= start + 2 {
        return Err(invalid());
    }
    let graph_name = &sql[tokens[start + 2].start..tokens[name_end].start];
    let mut graph = graph::lookup(engine, project, dataset, graph_name)?;
    for node in &mut graph.nodes {
        let mut properties: Vec<graph::Property> = Vec::new();
        for p in node.labels.iter().flat_map(|l| &l.properties) {
            if let Some(existing) = properties
                .iter()
                .find(|v| v.name.eq_ignore_ascii_case(&p.name))
            {
                if existing.expression != p.expression {
                    return Err(invalid());
                }
            } else {
                properties.push(p.clone());
            }
        }
        for label in &mut node.labels {
            label.properties = properties.clone();
        }
    }
    let rewriter = GraphRewriter {
        sql,
        tokens: &tokens,
        start,
        close,
        graph: &graph,
    };
    let i = match_i + 1;
    let metadata_required = uses_metadata(&tokens[start..close]);
    if tokens.get(i).is_some_and(|t| !t.quoted && t.text == "-") {
        return rewriter.rewrite_standalone_edge(i);
    }
    if !tokens.get(i).is_some_and(|t| !t.quoted && t.text == "(") {
        return Err(invalid());
    }
    let variable = &tokens.get(i + 1).ok_or_else(invalid)?.text;
    let has_label = tokens
        .get(i + 2)
        .is_some_and(|t| (!t.quoted && t.text == ":") || t.keyword("IS"));
    let candidates: Vec<_> = graph
        .nodes
        .iter()
        .flat_map(|node| {
            node.labels
                .iter()
                .enumerate()
                .filter(|(index, label)| {
                    if has_label {
                        tokens.get(i + 3).is_some_and(|t| {
                            label.name.eq_ignore_ascii_case(&t.text)
                                || (*index == 0
                                    && node.dynamic_label.is_some()
                                    && !node
                                        .labels
                                        .iter()
                                        .any(|l| l.name.eq_ignore_ascii_case(&t.text)))
                        })
                    } else {
                        *index == 0
                    }
                })
                .map(move |(_, label)| (node, label))
        })
        .collect();
    if candidates.is_empty() {
        return Err(invalid());
    }
    let (node, label) = candidates[0];
    let mut node_end = i + if has_label { 4 } else { 2 };
    let mut conditions = Vec::new();
    if tokens.get(node_end).is_some_and(|t| t.keyword("WHERE")) {
        let begin = node_end + 1;
        let mut nesting = 0usize;
        node_end = begin;
        while node_end < close {
            let t = &tokens[node_end];
            if !t.quoted && t.text == ")" {
                if nesting == 0 {
                    break;
                }
                nesting -= 1;
            } else if !t.quoted && t.text == "(" {
                nesting += 1;
            }
            node_end += 1;
        }
        if begin == node_end || node_end == close {
            return Err(invalid());
        }
        conditions.push(&sql[tokens[begin].start..tokens[node_end].start]);
    }
    if !tokens
        .get(node_end)
        .is_some_and(|t| !t.quoted && t.text == ")")
    {
        return Err(invalid());
    }
    if tokens
        .get(node_end + 1)
        .is_some_and(|t| t.keyword("OPTIONAL"))
    {
        let mut parser = PatternReader {
            tokens: &tokens,
            pos: node_end + 2,
        };
        parser.expect("MATCH")?;
        parser.expect("(")?;
        if !parser.name()?.eq_ignore_ascii_case(variable) {
            return Err(invalid());
        }
        let optional_label = parser.label()?;
        parser.expect(")")?;
        if optional
            || optional_label.is_some_and(|name| {
                !candidates
                    .iter()
                    .any(|(_, l)| l.name.eq_ignore_ascii_case(name))
            })
        {
            return Err(invalid());
        }
        let sources = candidates
            .iter()
            .filter(|(_, l)| optional_label.is_none_or(|name| l.name.eq_ignore_ascii_case(name)))
            .copied()
            .collect::<Vec<_>>();
        return rewriter.rewrite_edge(parser.pos - 1, &sources, variable, false, Some(&conditions));
    }
    if tokens
        .get(node_end + 1)
        .is_some_and(|t| !t.quoted && (t.text == "-" || t.text == "<"))
    {
        if !conditions.is_empty() {
            return Err(invalid());
        }
        return rewriter.rewrite_edge(node_end, &candidates, variable, optional, None);
    }
    if has_label && candidates.len() != 1 {
        return Err(invalid());
    }
    let mut columns = node_end + 1;
    if tokens.get(columns).is_some_and(|t| t.keyword("WHERE")) {
        let begin = columns + 1;
        let mut nesting = 0usize;
        columns = begin;
        while columns < close {
            let t = &tokens[columns];
            if nesting == 0 && (t.keyword("COLUMNS") || t.keyword("RETURN")) {
                break;
            }
            if !t.quoted {
                if t.text == "(" {
                    nesting += 1;
                }
                if t.text == ")" {
                    nesting = nesting.checked_sub(1).ok_or_else(invalid)?;
                }
            }
            columns += 1;
        }
        if begin == columns || columns == close {
            return Err(invalid());
        }
        conditions.push(&sql[tokens[begin].start..tokens[columns].start]);
    }
    let (raw_projection, raw_suffix) = selection(sql, &tokens, columns, close)?;
    let raw_projection = element_expressions(raw_projection, &[variable]);
    let suffix = element_expressions(raw_suffix, &[variable]);
    let conditions = conditions
        .into_iter()
        .map(|c| element_expressions(c, &[variable]))
        .collect::<Vec<_>>();
    if raw_projection.trim() == "*"
        || has_element_value(&raw_projection, &[variable])
        || has_element_value(&suffix, &[variable])
        || conditions.iter().any(|c| has_element_value(c, &[variable]))
    {
        return Err(invalid());
    }
    let pad_labeled =
        has_label && graph.nodes.len() > 1 && graph.nodes.iter().all(|n| !n.labels.is_empty());
    let rows: Vec<_> = if pad_labeled {
        graph.nodes.iter().map(|n| (n, &n.labels[0])).collect()
    } else {
        candidates.clone()
    };
    if pad_labeled
        && (tokens[start..close]
            .iter()
            .any(|t| t.text.eq_ignore_ascii_case("__bq_graph_node"))
            || rows
                .iter()
                .flat_map(|(_, l)| &l.properties)
                .any(|p| p.name.eq_ignore_ascii_case("__bq_graph_node")))
    {
        return Err(invalid());
    }
    if tokens[start..close]
        .iter()
        .any(|t| t.text.eq_ignore_ascii_case("__bq_graph_empty"))
        || rows
            .iter()
            .flat_map(|(_, l)| &l.properties)
            .any(|p| p.name.eq_ignore_ascii_case("__bq_graph_empty"))
    {
        return Err(invalid());
    }
    let projection_tokens = lex::tokens(&raw_projection, true);
    let projection = if projection_tokens.len() == 3
        && projection_tokens[0].text.eq_ignore_ascii_case(variable)
        && projection_tokens[1].text == "."
        && projection_tokens[2].text == "*"
    {
        let mut names: Vec<&str> = if has_label {
            label.properties.iter().map(|p| p.name.as_str()).collect()
        } else {
            candidates
                .iter()
                .flat_map(|(_, l)| l.properties.iter().map(|p| p.name.as_str()))
                .collect()
        };
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
            .iter()
            .map(|n| {
                format!(
                    "`{}`.`{}`",
                    variable.replace('`', "``"),
                    n.replace('`', "``")
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        if pad_labeled
            && projection_tokens
                .windows(3)
                .any(|w| w[1].text == "." && w[2].text == "*")
        {
            return Err(invalid());
        }
        raw_projection
    };
    let node_relations = rows
        .iter()
        .enumerate()
        .map(|(index, (node, label))| {
            let properties = label
                .properties
                .iter()
                .map(|p| format!("{} AS `{}`", p.expression, p.name.replace('`', "``")))
                .collect::<Vec<_>>()
                .join(", ");
            let properties = if properties.is_empty() {
                "1 AS __bq_graph_empty".to_owned()
            } else {
                properties
            };
            let tag = if pad_labeled {
                format!(", {index} AS __bq_graph_node")
            } else {
                String::new()
            };
            let metadata = if metadata_required || has_label && node.dynamic_label.is_some() {
                format!(", {}", metadata(node).join(", "))
            } else {
                String::new()
            };
            format!("(SELECT {properties}{metadata}{tag} FROM {})", node.table)
        })
        .collect::<Vec<_>>()
        .join(" FULL OUTER UNION ALL BY NAME ");
    let mut filters = conditions
        .iter()
        .map(|c| format!("({c})"))
        .collect::<Vec<_>>();
    if has_label
        && !node
            .labels
            .iter()
            .any(|label| label.name.eq_ignore_ascii_case(&tokens[i + 3].text))
    {
        let name = tokens[i + 3].text.replace('\'', "''");
        filters.push(format!("EXISTS(SELECT 1 FROM UNNEST(`{}`.__bq_graph_labels) AS __bq_label WHERE LOWER(__bq_label) = LOWER('{name}'))", variable.replace('`', "\\`")));
    }
    if pad_labeled {
        let index = rows
            .iter()
            .position(|(n, _)| n.alias.eq_ignore_ascii_case(&node.alias))
            .ok_or_else(invalid)?;
        filters.push(format!(
            "`{}`.__bq_graph_node = {index}",
            variable.replace('`', "``")
        ));
    }
    let filter = if filters.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", filters.join(" AND "))
    };
    let replacement = if optional {
        if tokens[start..close]
            .iter()
            .any(|t| t.text.eq_ignore_ascii_case("__bq_graph_seed"))
        {
            return Err(invalid());
        }
        let on = if filters.is_empty() {
            "TRUE".to_owned()
        } else {
            filters.join(" AND ")
        };
        format!(
            "(SELECT {projection} FROM (SELECT 1 AS __bq_graph_seed) AS __bq_graph_outer LEFT JOIN ({node_relations}) AS `{}` ON {on} {suffix})",
            variable.replace('`', "``")
        )
    } else {
        format!(
            "(SELECT {projection} FROM ({node_relations}) AS `{}`{filter} {suffix})",
            variable.replace('`', "``")
        )
    };
    let mut result = sql.to_owned();
    result.replace_range(tokens[start].start..tokens[close].end, &replacement);
    Ok(Some(result))
}

impl GraphRewriter<'_> {
    fn rewrite_edge(
        &self,
        end: usize,
        sources: &[(&graph::Element, &graph::Label)],
        source_var: &str,
        optional: bool,
        anchored: Option<&[&str]>,
    ) -> Result<Option<String>> {
        let Self {
            sql,
            tokens,
            start,
            close,
            graph,
        } = *self;
        let anonymous_names = (0..128)
            .map(|i| format!("__bq_graph_anon_{i}"))
            .collect::<Vec<_>>();
        struct Hop<'a> {
            edge: &'a graph::Element,
            label: &'a graph::Label,
            variable: &'a str,
            source: &'a graph::Endpoint,
            dest: &'a graph::Endpoint,
            dynamic_edge_label: Option<&'a str>,
            dynamic_target_label: Option<&'a str>,
        }
        let mut parser = PatternReader {
            tokens,
            pos: end + 1,
        };
        let mut nodes: Vec<(&graph::Element, &graph::Label, &str)> = Vec::new();
        let mut hops: Vec<Hop<'_>> = Vec::new();
        let mut aliases = Vec::<String>::new();
        let mut repeated = Vec::<Option<usize>>::new();
        let mut edge_aliases = Vec::<String>::new();
        let mut repeated_edges = Vec::<Option<usize>>::new();
        loop {
            let reverse = parser.eat("<");
            parser.expect("-")?;
            parser.expect("[")?;
            let variable = parser.name()?;
            let edge_name = parser.label()?;
            parser.expect("]")?;
            parser.expect("-")?;
            if !reverse {
                parser.expect(">")?;
            }
            parser.expect("(")?;
            let target_var = if parser
                .tokens
                .get(parser.pos)
                .is_some_and(|t| t.keyword(")"))
            {
                anonymous_names
                    .get(hops.len())
                    .ok_or_else(invalid)?
                    .as_str()
            } else {
                parser.name()?
            };
            let target_label = parser.label()?;
            parser.expect(")")?;
            let edges: Vec<_> = graph
                .edges
                .iter()
                .filter_map(|e| {
                    e.labels
                        .iter()
                        .find(|l| edge_name.is_none_or(|name| l.name.eq_ignore_ascii_case(name)))
                        .or_else(|| {
                            edge_name.and_then(|_| {
                                e.dynamic_label.as_ref().and_then(|_| e.labels.first())
                            })
                        })
                        .map(|l| (e, l))
                })
                .collect();
            if edges.len() != 1 {
                return Err(invalid());
            }
            let (edge, label) = edges[0];
            let (source, dest) = if reverse {
                (&edge.destination, &edge.source)
            } else {
                (&edge.source, &edge.destination)
            };
            let source = source.as_ref().ok_or_else(invalid)?;
            let dest = dest.as_ref().ok_or_else(invalid)?;
            if nodes.is_empty() {
                let (node, label) = sources
                    .iter()
                    .find(|(n, _)| n.alias.eq_ignore_ascii_case(&source.node))
                    .copied()
                    .ok_or_else(invalid)?;
                nodes.push((node, label, source_var));
                aliases.push(source_var.to_owned());
                repeated.push(None);
            }
            if !nodes
                .last()
                .unwrap()
                .0
                .alias
                .eq_ignore_ascii_case(&source.node)
            {
                return Err(invalid());
            }
            if nodes
                .iter()
                .any(|(_, _, v)| v.eq_ignore_ascii_case(variable))
                || hops
                    .iter()
                    .any(|h| h.variable.eq_ignore_ascii_case(target_var))
                || variable.eq_ignore_ascii_case(target_var)
            {
                return Err(invalid());
            }
            let previous_edge = hops
                .iter()
                .position(|h| h.variable.eq_ignore_ascii_case(variable));
            if let Some(previous) = previous_edge
                && (!hops[previous].edge.alias.eq_ignore_ascii_case(&edge.alias)
                    || edge.keys.is_empty())
            {
                return Err(invalid());
            }
            edge_aliases.push(if previous_edge.is_some() {
                format!("__bq_graph_repeat_edge_{}", hops.len())
            } else {
                variable.to_owned()
            });
            repeated_edges.push(previous_edge);
            let previous = nodes
                .iter()
                .position(|(_, _, v)| v.eq_ignore_ascii_case(target_var));
            let node = graph
                .nodes
                .iter()
                .find(|n| n.alias.eq_ignore_ascii_case(&dest.node))
                .ok_or_else(invalid)?;
            let node_label = node
                .labels
                .iter()
                .find(|l| target_label.is_none_or(|name| l.name.eq_ignore_ascii_case(name)))
                .or_else(|| {
                    target_label.and_then(|_| {
                        node.dynamic_label
                            .as_ref()
                            .and_then(|_| node.labels.first())
                    })
                })
                .ok_or_else(invalid)?;
            if let Some(previous) = previous
                && (!nodes[previous].0.alias.eq_ignore_ascii_case(&node.alias)
                    || node.keys.is_empty())
            {
                return Err(invalid());
            }
            let sql_alias = if previous.is_some() {
                format!("__bq_graph_repeat_{}", nodes.len())
            } else {
                target_var.to_owned()
            };
            nodes.push((node, node_label, target_var));
            aliases.push(sql_alias);
            repeated.push(previous);
            hops.push(Hop {
                edge,
                label,
                variable,
                source,
                dest,
                dynamic_edge_label: edge_name.filter(|name| {
                    !edge
                        .labels
                        .iter()
                        .any(|l| l.name.eq_ignore_ascii_case(name))
                }),
                dynamic_target_label: target_label.filter(|name| {
                    !node
                        .labels
                        .iter()
                        .any(|l| l.name.eq_ignore_ascii_case(name))
                }),
            });
            if !parser
                .tokens
                .get(parser.pos)
                .is_some_and(|t| !t.quoted && (t.text == "-" || t.text == "<"))
            {
                break;
            }
        }
        let metadata_required = uses_metadata(&tokens[start..close])
            || nodes.iter().any(|(n, _, _)| n.dynamic_label.is_some())
            || hops.iter().any(|h| h.edge.dynamic_label.is_some());
        let mut columns = parser.pos;
        let mut filter = "";
        if tokens.get(columns).is_some_and(|t| t.keyword("WHERE")) {
            let begin = columns;
            let mut nesting = 0usize;
            columns += 1;
            while columns < close {
                let t = &tokens[columns];
                if nesting == 0 && (t.keyword("COLUMNS") || t.keyword("RETURN")) {
                    break;
                }
                if !t.quoted && t.text == "(" {
                    nesting += 1;
                }
                if !t.quoted && t.text == ")" {
                    nesting = nesting.checked_sub(1).ok_or_else(invalid)?;
                }
                columns += 1;
            }
            if columns == close {
                return Err(invalid());
            }
            filter = &sql[tokens[begin].start..tokens[columns].start];
        }
        let (projection, suffix) = selection(sql, tokens, columns, close)?;
        let variables: Vec<&str> = nodes
            .iter()
            .map(|(_, _, v)| *v)
            .chain(hops.iter().map(|h| h.variable))
            .collect();
        let projection = element_expressions(projection, &variables);
        let suffix = element_expressions(suffix, &variables);
        let mut filter = element_expressions(filter, &variables);
        let mut dynamic_filters = Vec::new();
        let match_index = (start + 2..close)
            .find(|&i| tokens[i].keyword("MATCH"))
            .ok_or_else(invalid)?;
        if tokens
            .get(match_index + 3)
            .is_some_and(|t| t.keyword(":") || t.keyword("IS"))
            && let Some(label) = tokens.get(match_index + 4)
            && !nodes[0]
                .0
                .labels
                .iter()
                .any(|l| l.name.eq_ignore_ascii_case(&label.text))
        {
            dynamic_filters.push((aliases[0].as_str(), label.text.as_str()));
        }
        for (index, hop) in hops.iter().enumerate() {
            if let Some(label) = hop.dynamic_edge_label {
                dynamic_filters.push((&edge_aliases[index], label));
            }
            if let Some(label) = hop.dynamic_target_label {
                dynamic_filters.push((&aliases[index + 1], label));
            }
        }
        if anchored.is_some() && !dynamic_filters.is_empty() {
            return Err(invalid());
        }
        if !dynamic_filters.is_empty() {
            let conditions = dynamic_filters.iter().map(|(alias, label)| format!("EXISTS(SELECT 1 FROM UNNEST(`{}`.__bq_graph_labels) AS __bq_label WHERE LOWER(__bq_label) = LOWER('{}'))", alias.replace('`', "\\`"), label.replace('\'', "''"))).collect::<Vec<_>>().join(" AND ");
            if filter.trim().is_empty() {
                filter = format!("WHERE {conditions}");
            } else {
                filter.push_str(&format!(" AND {conditions}"));
            }
        }
        if projection.trim() == "*"
            || has_element_value(&projection, &variables)
            || has_element_value(&suffix, &variables)
            || has_element_value(&filter, &variables)
            || lex::tokens(&projection, true)
                .windows(3)
                .any(|w| w[1].text == "." && w[2].text == "*")
            || tokens[start..close]
                .iter()
                .any(|t| t.text.to_ascii_lowercase().starts_with("__bq_graph_"))
        {
            return Err(invalid());
        }
        let quote = |s: &str| format!("`{}`", s.replace('`', "``"));
        let relation = |element: &graph::Element,
                        label: &graph::Label,
                        keys: Vec<(String, String)>,
                        variable: &str|
         -> Result<String> {
            if label
                .properties
                .iter()
                .any(|p| p.name.to_ascii_lowercase().starts_with("__bq_graph_"))
            {
                return Err(invalid());
            }
            let mut fields = label
                .properties
                .iter()
                .map(|p| format!("{} AS {}", p.expression, quote(&p.name)))
                .collect::<Vec<_>>();
            if metadata_required {
                fields.extend(metadata(element));
            }
            fields.extend(
                keys.iter()
                    .map(|(source, target)| format!("{} AS {}", quote(source), quote(target))),
            );
            Ok(format!(
                "(SELECT {} FROM {}) AS {}",
                fields.join(", "),
                element.table,
                quote(variable)
            ))
        };
        let node_relation = |index: usize| -> Result<String> {
            let (node, label, _) = nodes[index];
            let mut keys = Vec::new();
            if repeated.iter().any(|v| v.is_some()) {
                keys.extend(
                    node.keys
                        .iter()
                        .enumerate()
                        .map(|(i, k)| (k.clone(), format!("__bq_graph_id_{i}"))),
                );
            }
            if index > 0 {
                keys.extend(
                    hops[index - 1]
                        .dest
                        .node_keys
                        .iter()
                        .enumerate()
                        .map(|(i, k)| (k.clone(), format!("__bq_graph_in_{i}"))),
                );
            }
            if index < hops.len() {
                keys.extend(
                    hops[index]
                        .source
                        .node_keys
                        .iter()
                        .enumerate()
                        .map(|(i, k)| (k.clone(), format!("__bq_graph_out_{i}"))),
                );
            }
            relation(node, label, keys, &aliases[index])
        };
        if anchored.is_some() && repeated.iter().skip(1).any(|v| *v == Some(0)) {
            return Err(invalid());
        }
        if anchored.is_some()
            && lex::tokens(&filter, true)
                .iter()
                .any(|t| t.text.eq_ignore_ascii_case(source_var))
        {
            return Err(invalid());
        }
        let mut from = node_relation(0)?;
        let mut optional_from = String::new();
        let mut anchor_join = String::new();
        for (index, hop) in hops.iter().enumerate() {
            let mut keys = hop
                .source
                .keys
                .iter()
                .enumerate()
                .map(|(i, k)| (k.clone(), format!("__bq_graph_s_{i}")))
                .collect::<Vec<_>>();
            keys.extend(
                hop.dest
                    .keys
                    .iter()
                    .enumerate()
                    .map(|(i, k)| (k.clone(), format!("__bq_graph_d_{i}"))),
            );
            if repeated_edges.iter().any(Option::is_some) {
                keys.extend(
                    hop.edge
                        .keys
                        .iter()
                        .enumerate()
                        .map(|(i, k)| (k.clone(), format!("__bq_graph_edge_id_{i}"))),
                );
            }
            let edge = relation(hop.edge, hop.label, keys, &edge_aliases[index])?;
            let src = (0..hop.source.keys.len())
                .map(|i| {
                    format!(
                        "{}.{} = {}.{}",
                        quote(&aliases[index]),
                        quote(&format!("__bq_graph_out_{i}")),
                        quote(&edge_aliases[index]),
                        quote(&format!("__bq_graph_s_{i}"))
                    )
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            let dst = (0..hop.dest.keys.len())
                .map(|i| {
                    format!(
                        "{}.{} = {}.{}",
                        quote(&aliases[index + 1]),
                        quote(&format!("__bq_graph_in_{i}")),
                        quote(&edge_aliases[index]),
                        quote(&format!("__bq_graph_d_{i}"))
                    )
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            let identity = repeated[index + 1].map_or(String::new(), |previous| {
                nodes[index + 1]
                    .0
                    .keys
                    .iter()
                    .enumerate()
                    .map(|(i, _)| {
                        format!(
                            " AND {}.{} = {}.{}",
                            quote(&aliases[previous]),
                            quote(&format!("__bq_graph_id_{i}")),
                            quote(&aliases[index + 1]),
                            quote(&format!("__bq_graph_id_{i}"))
                        )
                    })
                    .collect::<String>()
            });
            let edge_identity = repeated_edges[index].map_or(String::new(), |previous| {
                hop.edge
                    .keys
                    .iter()
                    .enumerate()
                    .map(|(i, _)| {
                        format!(
                            " AND {}.{} = {}.{}",
                            quote(&edge_aliases[previous]),
                            quote(&format!("__bq_graph_edge_id_{i}")),
                            quote(&edge_aliases[index]),
                            quote(&format!("__bq_graph_edge_id_{i}"))
                        )
                    })
                    .collect::<String>()
            });
            if anchored.is_some() {
                if index == 0 {
                    optional_from = format!(
                        "{edge} JOIN {} ON {dst}{identity}",
                        node_relation(index + 1)?
                    );
                    anchor_join = (0..hop.source.keys.len())
                        .map(|i| {
                            format!(
                                "{}.{} = __bq_graph_matches.{}",
                                quote(&aliases[0]),
                                quote(&format!("__bq_graph_out_{i}")),
                                quote(&format!("__bq_graph_anchor_{i}"))
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" AND ");
                } else {
                    optional_from.push_str(&format!(
                        " JOIN {edge} ON {src}{edge_identity} JOIN {} ON {dst}{identity}",
                        node_relation(index + 1)?
                    ));
                }
            }
            from.push_str(&format!(
                " JOIN {edge} ON {src}{edge_identity} JOIN {} ON {dst}{identity}",
                node_relation(index + 1)?
            ));
        }
        let replacement = if let Some(conditions) = anchored {
            if conditions
                .iter()
                .any(|c| has_element_value(c, &[source_var]))
            {
                return Err(invalid());
            }
            let mut names = Vec::<&str>::new();
            for variable in &variables {
                if !variable.eq_ignore_ascii_case(source_var)
                    && !names.iter().any(|v| v.eq_ignore_ascii_case(variable))
                {
                    names.push(variable);
                }
            }
            let mut values = names
                .iter()
                .map(|name| {
                    let label = nodes
                        .iter()
                        .find(|(_, _, v)| v.eq_ignore_ascii_case(name))
                        .map(|(_, l, _)| *l)
                        .or_else(|| {
                            hops.iter()
                                .find(|h| h.variable.eq_ignore_ascii_case(name))
                                .map(|h| h.label)
                        })
                        .ok_or_else(invalid)?;
                    if label.properties.is_empty() {
                        return Err(invalid());
                    }
                    let mut fields = label
                        .properties
                        .iter()
                        .map(|p| {
                            format!("{}.{} AS {}", quote(name), quote(&p.name), quote(&p.name))
                        })
                        .collect::<Vec<_>>();
                    if metadata_required {
                        fields.extend(
                            [
                                "__bq_graph_labels",
                                "__bq_graph_properties",
                                "__bq_graph_definition",
                            ]
                            .iter()
                            .map(|field| {
                                format!("{}.{} AS {}", quote(name), quote(field), quote(field))
                            }),
                        );
                        let element = nodes
                            .iter()
                            .find(|(_, _, v)| v.eq_ignore_ascii_case(name))
                            .map(|(e, _, _)| *e)
                            .or_else(|| {
                                hops.iter()
                                    .find(|h| h.variable.eq_ignore_ascii_case(name))
                                    .map(|h| h.edge)
                            })
                            .ok_or_else(invalid)?;
                        if !element.keys.is_empty() {
                            fields.push(format!(
                                "{}.__bq_graph_identity AS __bq_graph_identity",
                                quote(name)
                            ));
                        }
                    }
                    let fields = fields.join(", ");
                    Ok(format!("STRUCT({fields}) AS {}", quote(name)))
                })
                .collect::<Result<Vec<_>>>()?;
            values.extend(hops[0].source.keys.iter().enumerate().map(|(i, _)| {
                format!(
                    "{}.{} AS {}",
                    quote(hops[0].variable),
                    quote(&format!("__bq_graph_s_{i}")),
                    quote(&format!("__bq_graph_anchor_{i}"))
                )
            }));
            let source_filter = if conditions.is_empty() {
                String::new()
            } else {
                format!(
                    " WHERE {}",
                    conditions
                        .iter()
                        .map(|c| format!("({c})"))
                        .collect::<Vec<_>>()
                        .join(" AND ")
                )
            };
            format!(
                "(SELECT {projection} FROM {} LEFT JOIN (SELECT {} FROM {optional_from} {filter}) AS __bq_graph_matches ON {anchor_join} {source_filter} {suffix})",
                node_relation(0)?,
                values.join(", ")
            )
        } else if optional {
            let mut names = Vec::<&str>::new();
            for variable in &variables {
                if !names.iter().any(|v| v.eq_ignore_ascii_case(variable)) {
                    names.push(variable);
                }
            }
            let values = names
                .iter()
                .map(|name| {
                    let label = nodes
                        .iter()
                        .find(|(_, _, v)| v.eq_ignore_ascii_case(name))
                        .map(|(_, l, _)| *l)
                        .or_else(|| {
                            hops.iter()
                                .find(|h| h.variable.eq_ignore_ascii_case(name))
                                .map(|h| h.label)
                        })
                        .ok_or_else(invalid)?;
                    if label.properties.is_empty() {
                        return Err(invalid());
                    }
                    let mut fields = label
                        .properties
                        .iter()
                        .map(|p| {
                            format!("{}.{} AS {}", quote(name), quote(&p.name), quote(&p.name))
                        })
                        .collect::<Vec<_>>();
                    if metadata_required {
                        fields.extend(
                            [
                                "__bq_graph_labels",
                                "__bq_graph_properties",
                                "__bq_graph_definition",
                            ]
                            .iter()
                            .map(|field| {
                                format!("{}.{} AS {}", quote(name), quote(field), quote(field))
                            }),
                        );
                        let element = nodes
                            .iter()
                            .find(|(_, _, v)| v.eq_ignore_ascii_case(name))
                            .map(|(e, _, _)| *e)
                            .or_else(|| {
                                hops.iter()
                                    .find(|h| h.variable.eq_ignore_ascii_case(name))
                                    .map(|h| h.edge)
                            })
                            .ok_or_else(invalid)?;
                        if !element.keys.is_empty() {
                            fields.push(format!(
                                "{}.__bq_graph_identity AS __bq_graph_identity",
                                quote(name)
                            ));
                        }
                    }
                    let fields = fields.join(", ");
                    Ok(format!("STRUCT({fields}) AS {}", quote(name)))
                })
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            format!(
                "(SELECT {projection} FROM (SELECT 1 AS __bq_graph_seed) AS __bq_graph_outer LEFT JOIN (SELECT {values} FROM {from} {filter}) AS __bq_graph_matches ON TRUE {suffix})"
            )
        } else {
            format!("(SELECT {projection} FROM {from} {filter} {suffix})")
        };
        let mut result = sql.to_owned();
        result.replace_range(tokens[start].start..tokens[close].end, &replacement);
        Ok(Some(result))
    }

    fn rewrite_standalone_edge(&self, i: usize) -> Result<Option<String>> {
        let Self {
            sql,
            tokens,
            start,
            close,
            graph,
        } = *self;
        let is = |idx: usize, value: &str| {
            tokens
                .get(idx)
                .is_some_and(|t| !t.quoted && t.text == value)
        };
        if !is(i + 1, "[") {
            return Err(invalid());
        }
        let variable = &tokens.get(i + 2).ok_or_else(invalid)?.text;
        let mut pos = i + 3;
        let label = if is(pos, ":") || tokens.get(pos).is_some_and(|t| t.keyword("IS")) {
            let v = tokens.get(pos + 1).ok_or_else(invalid)?.text.as_str();
            pos += 2;
            Some(v)
        } else {
            None
        };
        let mut condition = None;
        if tokens.get(pos).is_some_and(|t| t.keyword("WHERE")) {
            let begin = pos + 1;
            pos = begin;
            let mut depth = 0usize;
            while pos < close {
                if is(pos, "]") && depth == 0 {
                    break;
                }
                if is(pos, "(") {
                    depth += 1;
                }
                if is(pos, ")") {
                    depth = depth.checked_sub(1).ok_or_else(invalid)?;
                }
                pos += 1;
            }
            if pos == close || pos == begin {
                return Err(invalid());
            }
            condition = Some(&sql[tokens[begin].start..tokens[pos].start]);
        }
        if !is(pos, "]") || !is(pos + 1, "-") || !is(pos + 2, ">") {
            return Err(invalid());
        }
        pos += 3;
        let (raw, suffix) = selection(sql, tokens, pos, close)?;
        if has_element_value(raw, &[variable])
            || has_element_value(suffix, &[variable])
            || condition.is_some_and(|c| has_element_value(c, &[variable]))
        {
            return Err(invalid());
        }
        let selected: Vec<_> = graph
            .edges
            .iter()
            .filter_map(|edge| {
                let matching = edge
                    .labels
                    .iter()
                    .find(|l| label.is_none_or(|v| l.name.eq_ignore_ascii_case(v)))?;
                Some((edge, matching))
            })
            .collect();
        if selected.is_empty() {
            if !graph.edges.is_empty()
                || label.is_some()
                || lex::tokens(raw, true)
                    .iter()
                    .any(|t| t.text.eq_ignore_ascii_case(variable))
                || condition.is_some()
            {
                return Err(invalid());
            }
            let replacement = format!("(SELECT {raw} WHERE FALSE {suffix})");
            let mut result = sql.to_owned();
            result.replace_range(tokens[start].start..tokens[close].end, &replacement);
            return Ok(Some(result));
        }
        let quote = |v: &str| format!("`{}`", v.replace('`', "``"));
        let mut names = Vec::<String>::new();
        let mut relations = Vec::new();
        for (edge, _) in &selected {
            let mut props: Vec<&graph::Property> = Vec::new();
            for p in edge.labels.iter().flat_map(|l| &l.properties) {
                if let Some(old) = props.iter().find(|v| v.name.eq_ignore_ascii_case(&p.name)) {
                    if old.expression != p.expression {
                        return Err(invalid());
                    }
                } else {
                    props.push(p);
                }
                if !names.iter().any(|v| v.eq_ignore_ascii_case(&p.name)) {
                    names.push(p.name.clone());
                }
            }
            let src = edge.source.as_ref().ok_or_else(invalid)?;
            let dst = edge.destination.as_ref().ok_or_else(invalid)?;
            let source = graph
                .nodes
                .iter()
                .find(|n| n.alias.eq_ignore_ascii_case(&src.node))
                .ok_or_else(invalid)?;
            let dest = graph
                .nodes
                .iter()
                .find(|n| n.alias.eq_ignore_ascii_case(&dst.node))
                .ok_or_else(invalid)?;
            let mut fields = props
                .iter()
                .map(|p| format!("{} AS {}", p.expression, quote(&p.name)))
                .collect::<Vec<_>>();
            let mut keys = src.keys.clone();
            keys.extend(dst.keys.clone());
            if props
                .iter()
                .any(|p| p.name.to_ascii_lowercase().starts_with("__bq_graph_"))
                || tokens[start..close]
                    .iter()
                    .any(|t| t.text.to_ascii_lowercase().starts_with("__bq_graph_"))
            {
                return Err(invalid());
            }
            fields.extend(keys.iter().enumerate().map(|(i, k)| {
                format!("{} AS {}", quote(k), quote(&format!("__bq_graph_key_{i}")))
            }));
            let left = src
                .node_keys
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    format!(
                        "__bq_s.{} = __bq_e.{}",
                        quote(k),
                        quote(&format!("__bq_graph_key_{i}"))
                    )
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            let right = dst
                .node_keys
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    format!(
                        "__bq_d.{} = __bq_e.{}",
                        quote(k),
                        quote(&format!("__bq_graph_key_{}", i + src.keys.len()))
                    )
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            let projection = props
                .iter()
                .map(|p| format!("__bq_e.{}", quote(&p.name)))
                .collect::<Vec<_>>()
                .join(", ");
            let projection = if projection.is_empty() {
                "1 AS __bq_graph_empty".to_owned()
            } else {
                projection
            };
            relations.push(format!("(SELECT {projection} FROM (SELECT {} FROM {}) AS __bq_e JOIN {} AS __bq_s ON {left} JOIN {} AS __bq_d ON {right})", fields.join(", "), edge.table, source.table, dest.table));
        }
        let p = lex::tokens(raw, true);
        let projection = if p.len() == 3
            && p[0].text.eq_ignore_ascii_case(variable)
            && p[1].text == "."
            && p[2].text == "*"
        {
            names.sort_by_key(|v| v.to_ascii_lowercase());
            names
                .iter()
                .map(|n| format!("{}.{}", quote(variable), quote(n)))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            raw.to_owned()
        };
        let filter = condition.map_or(String::new(), |c| format!(" WHERE {c}"));
        let relation = relations.join(" FULL OUTER UNION ALL BY NAME ");
        let replacement = format!(
            "(SELECT {projection} FROM ({relation}) AS {}{filter} {suffix})",
            quote(variable)
        );
        let mut result = sql.to_owned();
        result.replace_range(tokens[start].start..tokens[close].end, &replacement);
        Ok(Some(result))
    }
}
