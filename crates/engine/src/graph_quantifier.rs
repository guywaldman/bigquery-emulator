use crate::{Error, Result, lex};

fn invalid() -> Error {
    Error::InvalidQuery("unsupported graph path quantifier".into())
}

pub(super) fn rewrite(sql: &str) -> Result<Option<String>> {
    if !sql.contains('{') {
        return Ok(None);
    }
    let tokens = lex::tokens(sql, true);
    let Some(start) = tokens.iter().enumerate().find_map(|(i, t)| {
        (t.keyword("GRAPH_TABLE") && tokens.get(i + 1).is_some_and(|t| t.keyword("("))).then_some(i)
    }) else {
        return Ok(None);
    };
    let close = lex::closing_parenthesis(&tokens, start + 1).ok_or_else(invalid)?;
    let mut depth = 0usize;
    let mut pattern_end = close;
    for (i, token) in tokens.iter().enumerate().take(close).skip(start + 2) {
        if depth == 0
            && ["WHERE", "COLUMNS", "RETURN", "LET", "FILTER", "WITH"]
                .iter()
                .any(|word| token.keyword(word))
        {
            pattern_end = i;
            break;
        }
        if token.keyword("(") || token.keyword("[") {
            depth += 1;
        }
        if token.keyword(")") || token.keyword("]") {
            depth = depth.saturating_sub(1);
        }
    }
    let Some(q) = (start + 2..pattern_end).find(|&i| tokens[i].keyword("{")) else {
        return Ok(None);
    };
    if tokens[q + 1..pattern_end].iter().any(|t| t.keyword("{")) {
        return Err(invalid());
    }
    let min = tokens
        .get(q + 1)
        .and_then(|t| t.text.parse::<usize>().ok())
        .ok_or_else(invalid)?;
    let (max, end) = if tokens.get(q + 2).is_some_and(|t| t.keyword("}")) {
        (min, q + 2)
    } else if tokens.get(q + 2).is_some_and(|t| t.keyword(","))
        && tokens.get(q + 4).is_some_and(|t| t.keyword("}"))
    {
        (
            tokens[q + 3].text.parse::<usize>().map_err(|_| invalid())?,
            q + 4,
        )
    } else {
        return Err(invalid());
    };
    if min > max || max == 0 || max > 6 {
        return Err(invalid());
    }
    if q < 4 {
        return Err(invalid());
    }
    let subpath = tokens[q - 1].keyword(")");
    let tail_close = q - 2;
    let tail_open = if subpath {
        if !tokens[tail_close].keyword(")") {
            return Err(invalid());
        }
        let open = (start + 2..tail_close)
            .rev()
            .find(|&i| tokens[i].keyword("("))
            .ok_or_else(invalid)?;
        if open + 2 != tail_close {
            return Err(invalid());
        }
        Some(open)
    } else {
        None
    };
    let arrow_end = tail_open.map_or(q - 1, |open| open - 1);
    let forward = tokens[arrow_end].keyword(">")
        && tokens[arrow_end - 1].keyword("-")
        && tokens[arrow_end - 2].keyword("]");
    let backward = tokens[arrow_end].keyword("-") && tokens[arrow_end - 1].keyword("]");
    if !forward && !backward {
        return Err(invalid());
    }
    let edge_close = arrow_end - if forward { 2 } else { 1 };
    let edge_open = (start + 2..edge_close)
        .rev()
        .find(|&i| tokens[i].keyword("["))
        .ok_or_else(invalid)?;
    if edge_open == 0 || !tokens[edge_open - 1].keyword("-") || edge_open + 1 >= edge_close {
        return Err(invalid());
    }
    let edge_var = &tokens[edge_open + 1];
    if edge_var.quoted
        || !edge_var
            .text
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
    {
        return Err(invalid());
    }
    let edge_token = if forward {
        edge_open - 1
    } else if edge_open >= 2 && tokens[edge_open - 2].keyword("<") {
        edge_open - 2
    } else {
        return Err(invalid());
    };
    let wrapped = !subpath
        && edge_token > 0
        && tokens[edge_token - 1].keyword("(")
        && tokens.get(end + 1).is_some_and(|t| t.keyword(")"));
    let mut head_var = None;
    let mut tail_var = None;
    let edge_start = if subpath {
        if edge_token < 4 || !tokens[edge_token - 1].keyword(")") {
            return Err(invalid());
        }
        let head_close = edge_token - 1;
        let head_open = (start + 2..head_close)
            .rev()
            .find(|&i| tokens[i].keyword("("))
            .ok_or_else(invalid)?;
        if head_open + 2 != head_close
            || head_open == 0
            || !tokens[head_open - 1].keyword("(")
            || lex::closing_parenthesis(&tokens, head_open - 1) != Some(q - 1)
        {
            return Err(invalid());
        }
        head_var = Some(&tokens[head_open + 1]);
        tail_var = Some(&tokens[tail_open.unwrap() + 1]);
        head_open - 1
    } else if wrapped {
        edge_token - 1
    } else {
        edge_token
    };
    if edge_start == 0 || !tokens[edge_start - 1].keyword(")") {
        return Err(invalid());
    }
    let source_close = edge_start - 1;
    let source_open = (start + 2..source_close)
        .rev()
        .find(|&i| tokens[i].keyword("("))
        .ok_or_else(invalid)?;
    if lex::closing_parenthesis(&tokens, source_open) != Some(source_close) {
        return Err(invalid());
    }
    let source_var = tokens.get(source_open + 1).ok_or_else(invalid)?;
    let target_open = end + 1 + usize::from(wrapped);
    let target_close = lex::closing_parenthesis(&tokens, target_open).ok_or_else(invalid)?;
    let target_var = tokens.get(target_open + 1).ok_or_else(invalid)?;
    if source_var.quoted
        || target_var.quoted
        || source_var.text.eq_ignore_ascii_case(&edge_var.text)
        || target_var.text.eq_ignore_ascii_case(&edge_var.text)
    {
        return Err(invalid());
    }
    if let (Some(head), Some(tail)) = (head_var, tail_var)
        && ([head, tail].iter().any(|v| {
            v.quoted
                || [source_var, target_var, edge_var]
                    .iter()
                    .any(|other| v.text.eq_ignore_ascii_case(&other.text))
        }) || head.text.eq_ignore_ascii_case(&tail.text))
    {
        return Err(invalid());
    }
    let source_label = &sql[source_var.end..tokens[source_close].start];
    let target_label = &sql[target_var.end..tokens[target_close].start];
    if min == 0
        && !target_label.trim().is_empty()
        && !source_label
            .trim()
            .eq_ignore_ascii_case(target_label.trim())
    {
        return Err(invalid());
    }
    let match_i = (start + 2..source_open)
        .rfind(|&i| tokens[i].keyword("MATCH"))
        .ok_or_else(invalid)?;
    if tokens
        .get(match_i.wrapping_sub(1))
        .is_some_and(|t| t.keyword("OPTIONAL"))
    {
        return Err(invalid());
    }
    let mut pattern = match_i + 1;
    let path_var = if tokens.get(pattern + 1).is_some_and(|t| t.keyword("=")) {
        let name = &tokens[pattern];
        if name.quoted {
            return Err(invalid());
        }
        pattern += 2;
        Some(name.text.as_str())
    } else {
        None
    };
    let shortest = tokens.get(pattern).is_some_and(|t| t.keyword("ANY"))
        && tokens
            .get(pattern + 1)
            .is_some_and(|t| t.keyword("SHORTEST"));
    if shortest {
        pattern += 2;
    }
    if pattern != source_open {
        return Err(invalid());
    }
    if !tokens
        .get(target_close + 1)
        .is_some_and(|t| t.keyword("WHERE") || t.keyword("COLUMNS") || t.keyword("RETURN"))
    {
        return Err(invalid());
    }
    if (min != max || shortest)
        && tokens[target_close + 1..close].iter().any(|t| {
            [
                "GROUP", "HAVING", "ORDER", "LIMIT", "COUNT", "COUNTIF", "SUM", "AVG", "MIN", "MAX",
            ]
            .iter()
            .any(|name| t.keyword(name))
        })
    {
        return Err(invalid());
    }
    if tokens[start..close]
        .iter()
        .any(|t| t.text.to_ascii_lowercase().starts_with("bq_quant_"))
    {
        return Err(invalid());
    }
    let prefix = &sql[tokens[edge_token].start..edge_var.start];
    let suffix = &sql[edge_var.end..tokens[arrow_end].end];
    let target = &sql[tokens[target_open].start..tokens[target_close].end];
    let base = tokens[start].start;
    let mut branches = Vec::new();
    for n in min..=max {
        let mut expanded = String::new();
        for i in 0..n {
            expanded.push_str(prefix);
            expanded.push_str(&format!("bq_quant_edge_{i}"));
            expanded.push_str(suffix);
            if i + 1 == n {
                expanded.push_str(target);
            } else {
                expanded.push_str(&format!("(bq_quant_node_{i})"));
            }
        }
        let mut edits = vec![(tokens[edge_start].start, tokens[target_close].end, expanded)];
        if source_open != match_i + 1 {
            edits.push((tokens[match_i].end, tokens[source_open].start, " ".into()));
        }
        if shortest {
            let projection = (target_close + 1..close)
                .find(|&i| tokens[i].keyword("COLUMNS") || tokens[i].keyword("RETURN"))
                .ok_or_else(invalid)?;
            let at = if tokens[projection].keyword("COLUMNS") {
                let end = lex::closing_parenthesis(&tokens, projection + 1).ok_or_else(invalid)?;
                tokens[end].start
            } else {
                tokens[close].start
            };
            let destination = if n == 0 {
                &source_var.text
            } else {
                &target_var.text
            };
            edits.push((at, at, format!(", ELEMENT_ID({}) AS bq_quant_src, ELEMENT_ID({destination}) AS bq_quant_dst, {n} AS bq_quant_hops", source_var.text)));
        }
        let edges = (0..n)
            .map(|j| format!("bq_quant_edge_{j}"))
            .collect::<Vec<_>>();
        let mut groups = vec![(&edge_var.text, edges)];
        if let (Some(head), Some(tail)) = (head_var, tail_var) {
            let heads = (0..n)
                .map(|j| {
                    if j == 0 {
                        source_var.text.clone()
                    } else {
                        format!("bq_quant_node_{}", j - 1)
                    }
                })
                .collect();
            let tails = (0..n)
                .map(|j| {
                    if j + 1 == n {
                        target_var.text.clone()
                    } else {
                        format!("bq_quant_node_{j}")
                    }
                })
                .collect();
            groups.push((&head.text, heads));
            groups.push((&tail.text, tails));
        }
        let mut i = target_close + 1;
        while i < close {
            let t = &tokens[i];
            if t.keyword("PATH_LENGTH")
                && tokens.get(i + 1).is_some_and(|t| t.keyword("("))
                && tokens
                    .get(i + 2)
                    .is_some_and(|t| path_var.is_some_and(|name| t.text.eq_ignore_ascii_case(name)))
                && tokens.get(i + 3).is_some_and(|t| t.keyword(")"))
            {
                edits.push((t.start, tokens[i + 3].end, n.to_string()));
                i += 4;
                continue;
            }
            if t.keyword("ARRAY_LENGTH")
                && tokens.get(i + 1).is_some_and(|t| t.keyword("("))
                && tokens.get(i + 2).is_some_and(|t| {
                    groups
                        .iter()
                        .any(|(name, _)| t.text.eq_ignore_ascii_case(name))
                })
                && tokens.get(i + 3).is_some_and(|t| t.keyword(")"))
            {
                edits.push((t.start, tokens[i + 3].end, n.to_string()));
                i += 4;
                continue;
            }
            if t.keyword("ARRAY_AGG")
                && tokens.get(i + 1).is_some_and(|t| t.keyword("("))
                && tokens.get(i + 2).is_some_and(|t| {
                    groups
                        .iter()
                        .any(|(name, _)| t.text.eq_ignore_ascii_case(name))
                })
                && tokens.get(i + 3).is_some_and(|t| t.keyword("."))
                && tokens.get(i + 5).is_some_and(|t| t.keyword(")"))
            {
                if n == 0 {
                    return Err(invalid());
                }
                let field = &sql[tokens[i + 4].start..tokens[i + 4].end];
                let values = groups
                    .iter()
                    .find(|(name, _)| tokens[i + 2].text.eq_ignore_ascii_case(name))
                    .unwrap()
                    .1
                    .iter()
                    .map(|name| format!("{name}.{field}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                edits.push((t.start, tokens[i + 5].end, format!("[{values}]")));
                i += 6;
                continue;
            }
            if let Some((_, values)) = groups
                .iter()
                .find(|(name, _)| t.text.eq_ignore_ascii_case(name))
                && tokens.get(i + 1).is_some_and(|t| t.keyword("["))
            {
                let bracket = (i + 2..close)
                    .find(|&j| tokens[j].keyword("]"))
                    .ok_or_else(invalid)?;
                if n == 0
                    || !tokens.get(bracket + 1).is_some_and(|t| t.keyword("."))
                    || bracket + 2 >= close
                {
                    return Err(invalid());
                }
                let index = &tokens[i + 2..bracket];
                let valid_index = index.len() == 1 && index[0].text.parse::<usize>().is_ok()
                    || index.len() == 4
                        && (index[0].keyword("OFFSET")
                            || index[0].keyword("SAFE_OFFSET")
                            || index[0].keyword("ORDINAL")
                            || index[0].keyword("SAFE_ORDINAL"))
                        && index[1].keyword("(")
                        && index[2].text.parse::<usize>().is_ok()
                        && index[3].keyword(")");
                if !valid_index {
                    return Err(invalid());
                }
                let field = &sql[tokens[bracket + 2].start..tokens[bracket + 2].end];
                let entries = values
                    .iter()
                    .map(|name| format!("{name}.{field}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let subscript = &sql[tokens[i + 1].start..tokens[bracket].end];
                edits.push((
                    t.start,
                    tokens[bracket + 2].end,
                    format!("([{entries}]){subscript}"),
                ));
                i = bracket + 3;
                continue;
            }
            if groups
                .iter()
                .any(|(name, _)| t.text.eq_ignore_ascii_case(name))
            {
                return Err(invalid());
            }
            if path_var.is_some_and(|name| t.text.eq_ignore_ascii_case(name)) {
                return Err(invalid());
            }
            if n == 0
                && t.text.eq_ignore_ascii_case(&target_var.text)
                && tokens.get(i + 1).is_some_and(|t| t.keyword("."))
            {
                edits.push((t.start, t.end, source_var.text.clone()));
            }
            i += 1;
        }
        let mut branch = sql[base..tokens[close].end].to_owned();
        edits.sort_by_key(|(a, b, _)| (*a, *b));
        for (a, b, text) in edits.into_iter().rev() {
            branch.replace_range(a - base..b - base, &text);
        }
        branches.push(format!("SELECT * FROM {branch}"));
    }
    let mut result = sql.to_owned();
    let union = branches.join(" UNION ALL ");
    let replacement = if shortest {
        format!(
            "(SELECT * EXCEPT (bq_quant_src, bq_quant_dst, bq_quant_hops) FROM ({union}) QUALIFY ROW_NUMBER() OVER (PARTITION BY bq_quant_src, bq_quant_dst ORDER BY bq_quant_hops) = 1)"
        )
    } else {
        format!("({union})")
    };
    result.replace_range(base..tokens[close].end, &replacement);
    Ok(Some(result))
}
