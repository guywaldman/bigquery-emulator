use crate::lex;

fn linear_pipeline(sql: &str) -> Option<String> {
    let tokens = lex::tokens(sql, true);
    let start = tokens.iter().enumerate().find_map(|(i, t)| {
        (t.keyword("GRAPH_TABLE")
            && i > 0
            && (tokens[i - 1].keyword("FROM")
                || tokens[i - 1].keyword("JOIN")
                || tokens[i - 1].keyword(","))
            && tokens.get(i + 1).is_some_and(|t| t.keyword("(")))
        .then_some(i)
    })?;
    let close = lex::closing_parenthesis(&tokens, start + 1)?;
    let mut depth = 0usize;
    let mut operations = Vec::new();
    for (i, t) in tokens.iter().enumerate().take(close).skip(start + 2) {
        if !t.quoted {
            if ["(", "[", "{"].contains(&t.text.as_str()) {
                depth += 1;
                continue;
            }
            if [")", "]", "}"].contains(&t.text.as_str()) {
                depth = depth.checked_sub(1)?;
                continue;
            }
            if depth == 0
                && ["FILTER", "LET", "WITH", "RETURN", "NEXT"]
                    .iter()
                    .any(|word| t.keyword(word))
            {
                operations.push(i);
            }
        }
    }
    if operations.len() < 2
        || !tokens[*operations.last()?].keyword("RETURN")
        || operations.iter().any(|&i| tokens[i].keyword("NEXT"))
    {
        return None;
    }
    let first = operations[0];
    if !tokens[start + 2..first].iter().any(|t| t.keyword("MATCH")) {
        return None;
    }
    if tokens[start..close]
        .iter()
        .any(|t| t.text.to_ascii_lowercase().starts_with("__bq_gp_"))
    {
        return None;
    }
    let mut variables = Vec::new();
    for pair in tokens[start + 2..first].windows(2) {
        if (pair[0].keyword("(") || pair[0].keyword("["))
            && (pair[1].quoted
                || pair[1]
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_'))
            && !variables
                .iter()
                .any(|v: &String| v.eq_ignore_ascii_case(&pair[1].text))
        {
            variables.push(pair[1].text.clone());
        }
    }
    let mut properties: Vec<(String, String)> = Vec::new();
    for triple in tokens[first..close].windows(3) {
        if variables
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&triple[0].text))
            && triple[1].keyword(".")
            && triple[2].text != "*"
            && !properties.iter().any(|(v, p)| {
                v.eq_ignore_ascii_case(&triple[0].text) && p.eq_ignore_ascii_case(&triple[2].text)
            })
        {
            properties.push((triple[0].text.clone(), triple[2].text.clone()));
        }
    }
    let quote = |value: &str| format!("`{}`", value.replace('`', "\\`"));
    let projection = if properties.is_empty() {
        "1 AS __bq_gp_dummy".to_owned()
    } else {
        properties
            .iter()
            .enumerate()
            .map(|(i, (v, p))| format!("{}.{} AS __bq_gp_{i}", quote(v), quote(p)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let base = &sql[tokens[start + 2].start..tokens[first].start];
    let mut relation = format!("SELECT * FROM GRAPH_TABLE({base} RETURN {projection})");
    let mut graph_visible = true;
    let mut known = variables.clone();
    for (number, &op) in operations.iter().enumerate() {
        let end = operations.get(number + 1).copied().unwrap_or(close);
        let raw = sql[tokens[op].end..tokens[end].start].trim();
        if raw.is_empty() {
            return None;
        }
        let mut expr = raw.to_owned();
        let words = lex::tokens(raw, true);
        let mut replacements = Vec::new();
        for triple in words.windows(3) {
            if !triple[1].keyword(".") {
                continue;
            }
            if let Some(index) = properties.iter().position(|(v, p)| {
                v.eq_ignore_ascii_case(&triple[0].text) && p.eq_ignore_ascii_case(&triple[2].text)
            }) {
                replacements.push((triple[0].start, triple[2].end, format!("__bq_gp_{index}")));
            }
        }
        if tokens[op].keyword("WITH") || tokens[op].keyword("RETURN") {
            let mut nesting = 0usize;
            let mut begin = 0usize;
            for i in 0..=words.len() {
                let delimiter = if i == words.len() {
                    true
                } else {
                    let t = &words[i];
                    if t.keyword("(") || t.keyword("[") {
                        nesting += 1;
                    }
                    if t.keyword(")") || t.keyword("]") {
                        nesting = nesting.checked_sub(1)?;
                    }
                    nesting == 0
                        && (t.keyword(",")
                            || ["GROUP", "HAVING", "ORDER", "LIMIT", "OFFSET"]
                                .iter()
                                .any(|w| t.keyword(w)))
                };
                if !delimiter {
                    continue;
                }
                let mut item = &words[begin..i];
                if begin == 0
                    && item
                        .first()
                        .is_some_and(|t| t.keyword("DISTINCT") || t.keyword("ALL"))
                {
                    item = &item[1..];
                }
                if item.len() == 3
                    && item[1].keyword(".")
                    && properties.iter().any(|(v, p)| {
                        v.eq_ignore_ascii_case(&item[0].text)
                            && p.eq_ignore_ascii_case(&item[2].text)
                    })
                {
                    replacements.push((
                        item[2].end,
                        item[2].end,
                        format!(" AS {}", quote(&item[2].text)),
                    ));
                }
                if i < words.len() && !words[i].keyword(",") {
                    break;
                }
                begin = i + 1;
            }
        }
        replacements.sort_by_key(|(start, end, _)| (*start, *end));
        for (a, b, value) in replacements.into_iter().rev() {
            expr.replace_range(a..b, &value);
        }
        if tokens[op].keyword("FILTER") {
            relation = format!("SELECT * FROM ({relation}) AS __bq_gp_input WHERE {expr}");
        } else if tokens[op].keyword("LET") {
            let mut assignments = Vec::new();
            let mut nesting = 0usize;
            let mut begin = 0usize;
            for (i, t) in words.iter().enumerate() {
                if !t.quoted && ["(", "[", "{"].contains(&t.text.as_str()) {
                    nesting += 1;
                }
                if !t.quoted && [")", "]", "}"].contains(&t.text.as_str()) {
                    nesting = nesting.checked_sub(1)?;
                }
                if nesting == 0 && (t.keyword(",") || i + 1 == words.len()) {
                    let end = if t.keyword(",") { t.start } else { t.end };
                    assignments.push(raw[begin..end].trim());
                    begin = t.end;
                }
            }
            let mut names = Vec::new();
            for assignment in &assignments {
                let t = lex::tokens(assignment, true);
                if t.len() < 3
                    || !t[1].keyword("=")
                    || known
                        .iter()
                        .chain(&names)
                        .any(|n| n.eq_ignore_ascii_case(&t[0].text))
                {
                    return None;
                }
                names.push(t[0].text.clone());
            }
            let mut fields = Vec::new();
            for assignment in assignments {
                let t = lex::tokens(assignment, true);
                if t.iter().enumerate().skip(2).any(|(i, v)| {
                    !matches!(assignment.as_bytes().get(v.start), Some(b'\'' | b'"'))
                        && !t.get(i.wrapping_sub(1)).is_some_and(|p| p.keyword("."))
                        && names.iter().any(|n| n.eq_ignore_ascii_case(&v.text))
                }) {
                    return None;
                }
                let value = &assignment[t[1].end..];
                let vt = lex::tokens(value, true);
                let mut value = value.to_owned();
                let mut changes = Vec::new();
                for w in vt.windows(3) {
                    if w[1].keyword(".")
                        && let Some(i) = properties.iter().position(|(a, b)| {
                            a.eq_ignore_ascii_case(&w[0].text) && b.eq_ignore_ascii_case(&w[2].text)
                        })
                    {
                        changes.push((w[0].start, w[2].end, format!("__bq_gp_{i}")));
                    }
                }
                for (a, b, v) in changes.into_iter().rev() {
                    value.replace_range(a..b, &v);
                }
                fields.push(format!("({value}) AS {}", quote(&t[0].text)));
            }
            known.extend(names);
            relation = format!(
                "SELECT *, {} FROM ({relation}) AS __bq_gp_input",
                fields.join(", ")
            );
        } else {
            if raw == "*" && graph_visible {
                return None;
            }
            let translated = lex::tokens(&expr, true);
            let mut nesting = 0usize;
            let mut suffix = expr.len();
            for t in &translated {
                if nesting == 0
                    && ["GROUP", "HAVING", "ORDER", "LIMIT", "OFFSET"]
                        .iter()
                        .any(|w| t.keyword(w))
                {
                    suffix = t.start;
                    break;
                }
                if t.keyword("(") || t.keyword("[") {
                    nesting += 1;
                }
                if t.keyword(")") || t.keyword("]") {
                    nesting = nesting.checked_sub(1)?;
                }
            }
            let select = expr[..suffix].trim().to_owned();
            let tail = expr[suffix..].trim();
            let aggregate = words.windows(2).any(|w| {
                [
                    "COUNT",
                    "COUNTIF",
                    "SUM",
                    "AVG",
                    "MIN",
                    "MAX",
                    "ARRAY_AGG",
                    "STRING_AGG",
                ]
                .iter()
                .any(|v| w[0].keyword(v))
                    && w[1].keyword("(")
            });
            let group = if aggregate
                && !words
                    .windows(2)
                    .any(|w| w[0].keyword("GROUP") && w[1].keyword("BY"))
                && !words.iter().any(|w| w.keyword("OVER"))
            {
                " GROUP BY ALL"
            } else {
                ""
            };
            relation = format!("SELECT {select} FROM ({relation}) AS __bq_gp_input{group} {tail}");
            if tokens[op].keyword("WITH") {
                graph_visible = false;
                known.clear();
                let projected = lex::tokens(&select, true);
                for (i, token) in projected.iter().enumerate() {
                    if i > 0 && projected[i - 1].keyword("AS") {
                        known.push(token.text.clone());
                    }
                }
            }
        }
    }
    let mut result = sql.to_owned();
    result.replace_range(
        tokens[start].start..tokens[close].end,
        &format!("({relation})"),
    );
    Some(result)
}

fn statement(sql: &str) -> Option<String> {
    let start = sql.trim_start();
    if !start
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("GRAPH"))
        && !["--", "/*", "#"]
            .iter()
            .any(|prefix| start.starts_with(prefix))
    {
        return None;
    }
    let tokens = lex::tokens(sql, true);
    if !tokens.first().is_some_and(|t| t.keyword("GRAPH")) {
        return None;
    }
    let mut depth = 0usize;
    let mut seen_return = false;
    let mut end = sql.len();
    for (index, token) in tokens.iter().enumerate().skip(1) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            ";" if depth == 0 && index + 1 == tokens.len() => end = token.start,
            _ if depth == 0 && token.text.eq_ignore_ascii_case("RETURN") => seen_return = true,
            _ if depth == 0
                && seen_return
                && (token.text.eq_ignore_ascii_case("LIMIT")
                    || token.text.eq_ignore_ascii_case("OFFSET")
                    || token.text.eq_ignore_ascii_case("ORDER")
                        && tokens.get(index + 1).is_some_and(|next| next.keyword("BY"))) =>
            {
                end = token.start;
                break;
            }
            _ => {}
        }
    }
    let suffix = sql[end..].trim().trim_end_matches(';').trim();
    let body = sql[tokens[0].end..end].trim();
    Some(format!("SELECT * FROM GRAPH_TABLE({body}) {suffix}"))
}

fn with_projection(sql: &str) -> Option<String> {
    let tokens = lex::tokens(sql, true);
    for (start, token) in tokens.iter().enumerate() {
        if token.quoted
            || !token.text.eq_ignore_ascii_case("GRAPH_TABLE")
            || !tokens.get(start + 1).is_some_and(|t| t.text == "(")
            || start == 0
            || tokens[start - 1].quoted
            || !(tokens[start - 1].text == ","
                || ["FROM", "JOIN"]
                    .iter()
                    .any(|w| tokens[start - 1].text.eq_ignore_ascii_case(w)))
        {
            continue;
        }
        let mut depth = 1usize;
        let mut with = None;
        for index in start + 2..tokens.len() {
            let t = &tokens[index];
            if t.quoted {
                continue;
            }
            if t.text == "(" {
                depth += 1;
            }
            if t.text == ")" {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            if depth != 1 {
                continue;
            }
            if t.text.eq_ignore_ascii_case("NEXT") {
                break;
            }
            if t.text.eq_ignore_ascii_case("WITH") {
                if with.is_some() {
                    break;
                }
                with = Some(index);
            }
            if t.text.eq_ignore_ascii_case("RETURN") {
                let with = with?;
                if !tokens.get(index + 1).is_some_and(|t| t.text == "*")
                    || !tokens.get(index + 2).is_some_and(|t| t.text == ")")
                {
                    break;
                }
                let projection = sql[tokens[with].end..t.start].trim();
                if projection.is_empty() {
                    break;
                }
                let aggregate = tokens[with + 1..index].windows(2).any(|w| {
                    !w[0].quoted
                        && [
                            "COUNT",
                            "COUNTIF",
                            "SUM",
                            "AVG",
                            "MIN",
                            "MAX",
                            "ARRAY_AGG",
                            "STRING_AGG",
                        ]
                        .iter()
                        .any(|v| w[0].text.eq_ignore_ascii_case(v))
                        && w[1].text == "("
                });
                if aggregate && tokens[with + 1..index].iter().any(|t| t.keyword("OVER")) {
                    return None;
                }
                let has_group = tokens[with + 1..index].windows(2).any(|w| {
                    !w[0].quoted
                        && !w[1].quoted
                        && w[0].text.eq_ignore_ascii_case("GROUP")
                        && w[1].text.eq_ignore_ascii_case("BY")
                });
                let group = if aggregate && !has_group {
                    " GROUP BY ALL"
                } else {
                    ""
                };
                return Some(format!(
                    "{} RETURN {}{}{}",
                    &sql[..tokens[with].start],
                    projection,
                    group,
                    &sql[tokens[index + 1].end..]
                ));
            }
        }
    }
    None
}

pub(super) fn rewrite(sql: &str) -> Option<String> {
    let graph = statement(sql);
    let base = graph.as_deref().unwrap_or(sql);
    linear_pipeline(base)
        .or_else(|| with_projection(base))
        .or(graph)
}

#[cfg(test)]
mod tests {
    use crate::Engine;
    use serde_json::json;
    #[test]
    fn ignores_non_relation_function_calls() {
        assert!(super::rewrite("SELECT GRAPH_TABLE(g MATCH (n) WITH 1 AS x RETURN *)").is_none());
        assert!(super::rewrite("SELECT 'GRAPH_TABLE(g MATCH (n) WITH 1 AS x RETURN *)'").is_none());
    }
    #[test]
    fn graph_statement_returns_ordered_rows() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let config = json!({"defaultDataset":{"datasetId":"d"}});
        engine
            .query(
                "p",
                "CREATE TABLE people AS SELECT 2 AS id UNION ALL SELECT 1",
                &config,
            )
            .unwrap();
        engine
            .query(
                "p",
                "CREATE PROPERTY GRAPH g NODE TABLES (people KEY(id) LABEL Human PROPERTIES(id))",
                &config,
            )
            .unwrap();
        let rows = engine
            .query(
                "p",
                "GRAPH g MATCH (n:Human) RETURN n.id AS id ORDER BY id LIMIT 1",
                &config,
            )
            .unwrap()
            .rows;
        assert_eq!(rows, vec![json!({"id":1})]);
        let rows = engine
            .query(
                "p",
                "SELECT * FROM GRAPH_TABLE(g MATCH (n:Human) WITH n.id AS id RETURN *) ORDER BY id",
                &config,
            )
            .unwrap()
            .rows;
        assert_eq!(rows, vec![json!({"id":1}), json!({"id":2})]);
        let rows = engine
            .query(
                "p",
                "SELECT * FROM GRAPH_TABLE(g MATCH (n:Human) WITH COUNT(*) AS count RETURN *)",
                &config,
            )
            .unwrap()
            .rows;
        assert_eq!(rows, vec![json!({"count":2})]);
        let rows = engine.query("p", "SELECT * FROM GRAPH_TABLE(g MATCH (n:Human) WITH n.id - n.id AS k, COUNT(*) AS c RETURN *)", &config).unwrap().rows;
        assert_eq!(rows, vec![json!({"k":0,"c":2})]);
        let rows = engine
            .query(
                "p",
                "GRAPH g MATCH (n:Human) RETURN n.id AS id ORDER BY id DESC LIMIT 1;",
                &config,
            )
            .unwrap()
            .rows;
        assert_eq!(rows, vec![json!({"id":2})]);
        let rows = engine.query("p", "-- comment\nGRAPH g MATCH (n:Human) RETURN 'ORDER BY' AS text, n.id AS id ORDER BY id LIMIT 1;", &config).unwrap().rows;
        assert_eq!(rows, vec![json!({"text":"ORDER BY","id":1})]);
        assert!(
            engine
                .query("p", "GRAPH g MATCH (n:Human) RETURN missing.id", &config)
                .is_err()
        );
    }
}
