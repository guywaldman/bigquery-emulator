use crate::lex;

pub(super) fn rewrite(sql: &str) -> Option<String> {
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
    if tokens[start..close]
        .iter()
        .any(|t| t.text.to_ascii_lowercase().starts_with("__bq_chain_"))
    {
        return None;
    }
    let mut depth = 0usize;
    let mut matches = Vec::new();
    let mut returning = None;
    for i in start + 2..close {
        let t = &tokens[i];
        if t.quoted {
            continue;
        }
        if t.keyword("(") || t.keyword("[") || t.keyword("{") {
            depth += 1;
            continue;
        }
        if t.keyword(")") || t.keyword("]") || t.keyword("}") {
            depth = depth.checked_sub(1)?;
            continue;
        }
        if depth != 0 {
            continue;
        }
        if t.keyword("MATCH") {
            let optional = i > start + 2 && tokens[i - 1].keyword("OPTIONAL");
            matches.push((if optional { i - 1 } else { i }, i, optional));
        } else if t.keyword("RETURN") {
            returning = Some(i);
            break;
        } else if ["WITH", "LET", "FILTER", "NEXT", "COLUMNS"]
            .iter()
            .any(|w| t.keyword(w))
        {
            return None;
        }
    }
    let returning = returning?;
    if matches.len() < 2 || matches[0].2 {
        return None;
    }
    let graph = sql[tokens[start + 2].start..tokens[matches[0].0].start].trim();
    let mut variables = Vec::<String>::new();
    let mut patterns = Vec::new();
    for (index, &(begin, m, optional)) in matches.iter().enumerate() {
        let end = matches.get(index + 1).map_or(returning, |v| v.0);
        let mut local = Vec::new();
        for i in m + 1..end.saturating_sub(1) {
            let t = &tokens[i];
            if !(t.keyword("(") || t.keyword("[")) {
                continue;
            }
            if i != m + 1
                && !tokens
                    .get(i.wrapping_sub(1))
                    .is_some_and(|p| p.keyword("-") || p.keyword(">") || p.keyword(","))
            {
                continue;
            }
            let name = &tokens[i + 1];
            if name.keyword(")") || name.keyword("]") {
                continue;
            }
            if !name
                .text
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
            {
                return None;
            }
            if !local
                .iter()
                .any(|v: &String| v.eq_ignore_ascii_case(&name.text))
            {
                local.push(name.text.clone());
            }
            if !variables.iter().any(|v| v.eq_ignore_ascii_case(&name.text)) {
                variables.push(name.text.clone());
            }
        }
        if local.is_empty() {
            return None;
        }
        let pattern = sql[tokens[m].end..tokens[end].start].trim();
        let _ = begin;
        patterns.push((optional, pattern, local));
    }
    let raw = sql[tokens[returning].end..tokens[close].start].trim();
    if raw.is_empty() || raw == "*" {
        return None;
    }
    let words = lex::tokens(raw, true);
    let mut properties = Vec::<(usize, String)>::new();
    let mut replacements = Vec::new();
    for i in 0..words.len() {
        if words
            .get(i.wrapping_sub(1))
            .is_some_and(|t| t.keyword(".") || t.keyword("AS"))
            || matches!(raw.as_bytes().get(words[i].start), Some(b'\'' | b'"'))
        {
            continue;
        }
        let Some(variable) = variables
            .iter()
            .position(|v| v.eq_ignore_ascii_case(&words[i].text))
        else {
            continue;
        };
        if !words.get(i + 1).is_some_and(|t| t.keyword(".")) {
            return None;
        }
        let field = words.get(i + 2)?;
        if field.text == "*" {
            return None;
        }
        let p = properties
            .iter()
            .position(|(v, n)| *v == variable && n.eq_ignore_ascii_case(&field.text))
            .unwrap_or_else(|| {
                properties.push((variable, field.text.clone()));
                properties.len() - 1
            });
        replacements.push((words[i].start, field.end, format!("__bq_chain_p{p}")));
    }
    let mut depth = 0usize;
    let mut begin = 0usize;
    for i in 0..=words.len() {
        let delimiter = if i == words.len() {
            true
        } else {
            let t = &words[i];
            if t.keyword("(") || t.keyword("[") {
                depth += 1;
            }
            if t.keyword(")") || t.keyword("]") {
                depth = depth.checked_sub(1)?;
            }
            depth == 0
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
            && variables
                .iter()
                .any(|v| v.eq_ignore_ascii_case(&item[0].text))
        {
            replacements.push((
                item[2].end,
                item[2].end,
                format!(" AS `{}`", item[2].text.replace('`', "\\`")),
            ));
        }
        if i < words.len() && !words[i].keyword(",") {
            break;
        }
        begin = i + 1;
    }
    replacements.sort_by_key(|(start, end, _)| (*start, *end));
    let quote = |s: &str| format!("`{}`", s.replace('`', "\\`"));
    let mut relation = String::new();
    let mut bound = Vec::<usize>::new();
    for (step, (optional, pattern, local)) in patterns.iter().enumerate() {
        let ids = local
            .iter()
            .map(|name| {
                variables
                    .iter()
                    .position(|v| v.eq_ignore_ascii_case(name))
                    .unwrap()
            })
            .collect::<Vec<_>>();
        let mut select = ids
            .iter()
            .map(|&i| format!("ELEMENT_ID({}) AS __bq_chain_i{i}", quote(&variables[i])))
            .collect::<Vec<_>>();
        select.extend(
            properties
                .iter()
                .enumerate()
                .filter(|(_, (v, _))| ids.contains(v))
                .map(|(i, (v, p))| {
                    format!("{}.{} AS __bq_chain_p{i}", quote(&variables[*v]), quote(p))
                }),
        );
        let matched = format!(
            "SELECT * FROM GRAPH_TABLE({graph} MATCH {pattern} RETURN {})",
            select.join(", ")
        );
        if step == 0 {
            relation = matched;
            bound = ids;
            continue;
        }
        let shared = ids
            .iter()
            .filter(|i| bound.contains(i))
            .copied()
            .collect::<Vec<_>>();
        let on = if shared.is_empty() {
            "TRUE".to_owned()
        } else {
            shared
                .iter()
                .map(|i| format!("__bq_chain_old.__bq_chain_i{i} = __bq_chain_new.__bq_chain_i{i}"))
                .collect::<Vec<_>>()
                .join(" AND ")
        };
        let new_ids = ids
            .iter()
            .filter(|i| !bound.contains(i))
            .copied()
            .collect::<Vec<_>>();
        let mut added = new_ids
            .iter()
            .map(|i| format!("__bq_chain_new.__bq_chain_i{i}"))
            .collect::<Vec<_>>();
        added.extend(
            properties
                .iter()
                .enumerate()
                .filter(|(_, (v, _))| new_ids.contains(v))
                .map(|(i, _)| format!("__bq_chain_new.__bq_chain_p{i}")),
        );
        let select = if added.is_empty() {
            "__bq_chain_old.*".to_owned()
        } else {
            format!("__bq_chain_old.*, {}", added.join(", "))
        };
        relation = format!(
            "SELECT {select} FROM ({relation}) AS __bq_chain_old {} JOIN ({matched}) AS __bq_chain_new ON {on}",
            if *optional { "LEFT" } else { "INNER" }
        );
        bound.extend(new_ids);
    }
    let mut result_projection = raw.to_owned();
    for (a, b, value) in replacements.into_iter().rev() {
        result_projection.replace_range(a..b, &value);
    }
    let translated = lex::tokens(&result_projection, true);
    let mut nesting = 0usize;
    let mut suffix = result_projection.len();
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
    let projection = result_projection[..suffix].trim();
    let suffix = result_projection[suffix..].trim();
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
    let query =
        format!("(SELECT {projection} FROM ({relation}) AS __bq_chain_result{group} {suffix})");
    let mut result = sql.to_owned();
    result.replace_range(tokens[start].start..tokens[close].end, &query);
    Some(result)
}
