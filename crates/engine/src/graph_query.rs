use crate::{Engine, Error, Result, graph, lex};

fn invalid() -> Error {
    Error::InvalidQuery("unsupported graph query pattern".into())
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
                        tokens
                            .get(i + 3)
                            .is_some_and(|t| label.name.eq_ignore_ascii_case(&t.text))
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
    let (raw_projection, suffix) = selection(sql, &tokens, columns, close)?;
    if has_element_value(raw_projection, &[variable])
        || has_element_value(suffix, &[variable])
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
    let projection_tokens = lex::tokens(raw_projection, true);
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
        raw_projection.to_owned()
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
            format!("(SELECT {properties}{tag} FROM {})", node.table)
        })
        .collect::<Vec<_>>()
        .join(" FULL OUTER UNION ALL BY NAME ");
    let mut filters = conditions
        .iter()
        .map(|c| format!("({c})"))
        .collect::<Vec<_>>();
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
        struct Hop<'a> {
            edge: &'a graph::Element,
            label: &'a graph::Label,
            variable: &'a str,
            source: &'a graph::Endpoint,
            dest: &'a graph::Endpoint,
        }
        let mut parser = PatternReader {
            tokens,
            pos: end + 1,
        };
        let mut nodes: Vec<(&graph::Element, &graph::Label, &str)> = Vec::new();
        let mut hops: Vec<Hop<'_>> = Vec::new();
        let mut aliases = Vec::<String>::new();
        let mut repeated = Vec::<Option<usize>>::new();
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
            let target_var = parser.name()?;
            let target_label = parser.label()?;
            parser.expect(")")?;
            let edges: Vec<_> = graph
                .edges
                .iter()
                .filter_map(|e| {
                    e.labels
                        .iter()
                        .find(|l| edge_name.is_none_or(|name| l.name.eq_ignore_ascii_case(name)))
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
                || hops.iter().any(|h| {
                    h.variable.eq_ignore_ascii_case(variable)
                        || h.variable.eq_ignore_ascii_case(target_var)
                })
                || variable.eq_ignore_ascii_case(target_var)
            {
                return Err(invalid());
            }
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
                .ok_or_else(invalid)?;
            if let Some(previous) = previous {
                if !nodes[previous].0.alias.eq_ignore_ascii_case(&node.alias)
                    || node.keys.is_empty()
                {
                    return Err(invalid());
                }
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
            });
            if !parser
                .tokens
                .get(parser.pos)
                .is_some_and(|t| !t.quoted && (t.text == "-" || t.text == "<"))
            {
                break;
            }
        }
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
        if has_element_value(projection, &variables)
            || has_element_value(suffix, &variables)
            || has_element_value(filter, &variables)
            || lex::tokens(projection, true)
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
            && lex::tokens(filter, true)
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
            let edge = relation(hop.edge, hop.label, keys, hop.variable)?;
            let src = (0..hop.source.keys.len())
                .map(|i| {
                    format!(
                        "{}.{} = {}.{}",
                        quote(&aliases[index]),
                        quote(&format!("__bq_graph_out_{i}")),
                        quote(hop.variable),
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
                        quote(hop.variable),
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
                        " JOIN {edge} ON {src} JOIN {} ON {dst}{identity}",
                        node_relation(index + 1)?
                    ));
                }
            }
            from.push_str(&format!(
                " JOIN {edge} ON {src} JOIN {} ON {dst}{identity}",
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
                    let fields = label
                        .properties
                        .iter()
                        .map(|p| {
                            format!("{}.{} AS {}", quote(name), quote(&p.name), quote(&p.name))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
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
                    let fields = label
                        .properties
                        .iter()
                        .map(|p| {
                            format!("{}.{} AS {}", quote(name), quote(&p.name), quote(&p.name))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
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
