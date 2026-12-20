use crate::lexer::{skip_comment, skip_quoted};
use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    let sql = super::pipe_if::rewrite(sql, 0)?;
    match sql {
        Cow::Borrowed(sql) => nested(sql, 0),
        Cow::Owned(sql) => Ok(Cow::Owned(nested(&sql, 0)?.into_owned())),
    }
}

fn nested(sql: &str, depth: usize) -> Result<Cow<'_, str>, &'static str> {
    if !sql.contains("|>") {
        return Ok(Cow::Borrowed(sql));
    }
    if depth >= 64 {
        return Err("pipe nesting limit exceeded");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut output = String::new();
    let mut last = 0;
    let mut i = 0;
    let mut stage_start = 0;
    let mut changed = false;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = skip_comment(&chars, i)? {
            i = end;
        } else if chars[i] == '(' {
            let start = i;
            i = crate::lexer::parenthesis_end(&chars, start)?;
            let has_pipe = chars[start + 1..i - 1].windows(2).any(|p| p == ['|', '>']);
            let recursive_operand = has_pipe && {
                let stage: String = chars[stage_start..start].iter().collect();
                let (kind, rest) = super::split_keyword(stage.trim_start());
                let (union, _) = super::split_keyword(rest);
                kind.eq_ignore_ascii_case("RECURSIVE") && union.eq_ignore_ascii_case("UNION")
            };
            if has_pipe && !recursive_operand {
                let inner: String = chars[start + 1..i - 1].iter().collect();
                let rewritten = nested(&inner, depth + 1)?;
                if rewritten != inner {
                    output.extend(chars[last..start + 1].iter());
                    output.push_str(&rewritten);
                    output.push(')');
                    last = i;
                    changed = true;
                }
            }
        } else if chars[i] == '|' && chars.get(i + 1) == Some(&'>') {
            i += 2;
            stage_start = i;
        } else {
            i += 1;
        }
    }
    if changed {
        output.extend(chars[last..].iter());
        Ok(Cow::Owned(rewrite_top(&output, depth)?.into_owned()))
    } else {
        rewrite_top(sql, depth)
    }
}

fn split_initial_with(query: &str) -> Result<Option<(String, String)>, &'static str> {
    if !super::first_keyword(query).eq_ignore_ascii_case("WITH") {
        return Ok(None);
    }
    let chars: Vec<char> = query.chars().collect();
    let Some(main) = crate::recursive_sets::tokens(&chars)?
        .into_iter()
        .find(|t| t.depth == 0 && (t.word == "SELECT" || t.word == "FROM"))
    else {
        return Ok(None);
    };
    let prefix: String = chars[..main.start].iter().collect();
    let body: String = chars[main.start..].iter().collect();
    let body = if main.word == "FROM" {
        format!("SELECT * {body}")
    } else {
        body
    };
    Ok(Some((prefix, body)))
}

fn pipe_with_definitions(rest: &str) -> Result<String, &'static str> {
    let chars: Vec<char> = format!("({rest}\n)").chars().collect();
    let (definitions, _) = crate::lexer::function_args(&chars, 0)?;
    if definitions.is_empty() {
        return Err("empty pipe WITH");
    }
    let mut names: Vec<String> = Vec::new();
    let mut output = Vec::new();
    for definition in definitions {
        let definition = definition.trim();
        let chars: Vec<char> = definition.chars().collect();
        let name_end = if chars.first() == Some(&'`') {
            skip_quoted(&chars, 0).ok_or("invalid pipe WITH name")?
        } else {
            chars
                .iter()
                .position(|c| !(c.is_ascii_alphanumeric() || *c == '_'))
                .unwrap_or(chars.len())
        };
        let name: String = chars[..name_end].iter().collect();
        if !super::valid_struct_alias(&name) || names.iter().any(|n| n.eq_ignore_ascii_case(&name))
        {
            return Err("invalid pipe WITH name");
        }
        names.push(name.clone());
        let after: String = chars[name_end..].iter().collect();
        let (as_word, body) = super::split_keyword(&after);
        if !as_word.eq_ignore_ascii_case("AS") {
            return Err("invalid pipe WITH definition");
        }
        let body = body.trim();
        let body_chars: Vec<char> = body.chars().collect();
        if body_chars.first() != Some(&'(') {
            return Err("invalid pipe WITH definition");
        }
        let end = crate::lexer::parenthesis_end(&body_chars, 0)?;
        if crate::recursive_sets::skip_trivia(&body_chars, end)? != body_chars.len() {
            return Err("invalid pipe WITH definition");
        }
        let query: String = body_chars[1..end - 1].iter().collect();
        let query = query.trim();
        let query = if super::first_keyword(query).eq_ignore_ascii_case("FROM") {
            format!("SELECT * {query}")
        } else {
            query.to_string()
        };
        output.push(format!("{name} AS ({query}\n)"));
    }
    Ok(output.join(", "))
}

fn order_suffix(item: &str) -> (&str, String) {
    fn last_word(s: &str) -> Option<(&str, &str)> {
        let s = s.trim_end();
        let i = s.rfind(char::is_whitespace)?;
        Some((s[..i].trim_end(), s[i..].trim()))
    }
    let mut body = item.trim_end();
    let mut nulls = None;
    if let Some((prefix, last)) = last_word(body)
        && ["FIRST", "LAST"]
            .iter()
            .any(|w| last.eq_ignore_ascii_case(w))
        && let Some((before, nulls_word)) = last_word(prefix)
        && nulls_word.eq_ignore_ascii_case("NULLS")
    {
        nulls = Some(last.to_ascii_uppercase());
        body = before;
    }
    let mut direction = None;
    if let Some((prefix, last)) = last_word(body)
        && ["ASC", "DESC"].iter().any(|w| last.eq_ignore_ascii_case(w))
    {
        direction = Some(last.to_ascii_uppercase());
        body = prefix;
    }
    if nulls.is_some() && direction.is_none() {
        return (item.trim_end(), String::new());
    }
    let mut suffix = String::new();
    if let Some(direction) = direction {
        suffix.push(' ');
        suffix.push_str(&direction);
    }
    if let Some(nulls) = nulls {
        suffix.push_str(" NULLS ");
        suffix.push_str(&nulls);
    }
    (body, suffix)
}

fn named_window_references(projection: &str, windows: &str) -> Result<String, &'static str> {
    let defs: Vec<char> = format!("({windows}\n)").chars().collect();
    let (defs, _) = crate::lexer::function_args(&defs, 0)?;
    let names = defs
        .iter()
        .filter_map(|def| super::clause(def, "AS").map(|(name, _)| name.trim()))
        .collect::<Vec<_>>();
    let chars: Vec<char> = projection.chars().collect();
    let tokens = crate::recursive_sets::tokens(&chars)?;
    let mut changes = Vec::new();
    for token in tokens.iter().filter(|t| t.depth == 0 && t.word == "OVER") {
        let open = crate::recursive_sets::skip_trivia(&chars, token.end)?;
        if chars.get(open) != Some(&'(') {
            continue;
        }
        let end = crate::lexer::parenthesis_end(&chars, open)?;
        let name: String = chars[open + 1..end - 1].iter().collect();
        let name = name.trim();
        if super::valid_struct_alias(name) && names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            changes.push((open, end, name.to_string()));
        }
    }
    if changes.is_empty() {
        return Ok(projection.to_string());
    }
    let mut output = chars;
    for (start, end, name) in changes.into_iter().rev() {
        output.splice(start..end, name.chars());
    }
    Ok(output.into_iter().collect())
}

fn initial_table_alias(first: &str) -> Option<&str> {
    let first = first.trim();
    let source = first.get(4..)?.trim();
    if !first.get(..4)?.eq_ignore_ascii_case("FROM") {
        return None;
    }
    let (source, alias) = source.rsplit_once(char::is_whitespace)?;
    let source = source.trim_end();
    let source = source
        .rsplit_once(char::is_whitespace)
        .filter(|(_, word)| word.eq_ignore_ascii_case("AS"))
        .map_or(source, |(name, _)| name.trim_end());
    if source.is_empty()
        || !source
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '`'))
        || !super::valid_struct_alias(alias)
        || ["AS", "JOIN", "WHERE"]
            .iter()
            .any(|w| alias.eq_ignore_ascii_case(w))
    {
        return None;
    }
    Some(alias)
}

fn implicit_table_alias<'a>(first: &'a str, later: &[String]) -> Option<&'a str> {
    let first = first.trim();
    if !first.get(..4)?.eq_ignore_ascii_case("FROM") {
        return None;
    }
    let name = first.get(4..)?.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    later
        .iter()
        .any(|part| {
            let chars: Vec<char> = part.chars().collect();
            crate::recursive_sets::tokens(&chars)
                .ok()
                .is_some_and(|tokens| {
                    tokens.iter().any(|token| {
                        token.word.eq_ignore_ascii_case(name)
                            && (token.start == 0 || chars[token.start - 1] != '.')
                            && crate::recursive_sets::skip_trivia(&chars, token.end)
                                .ok()
                                .is_some_and(|i| chars.get(i) == Some(&'.'))
                    })
                })
        })
        .then_some(name)
}

fn contains_window_expression(chars: &[char], depth: usize) -> Result<bool, &'static str> {
    if depth >= 64 {
        return Err("pipe expression nesting limit exceeded");
    }
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = skip_comment(chars, i)? {
            i = end;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(chars, i).ok_or("unterminated quote")?;
            continue;
        }
        if chars[i] == '(' {
            let end = crate::lexer::parenthesis_end(chars, i)?;
            let inner = &chars[i + 1..end - 1];
            let start = crate::recursive_sets::skip_trivia(inner, 0)?;
            let word: String = inner[start..]
                .iter()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            if !["SELECT", "WITH", "FROM"]
                .iter()
                .any(|w| word.eq_ignore_ascii_case(w))
                && contains_window_expression(inner, depth + 1)?
            {
                return Ok(true);
            }
            i = end;
            continue;
        }
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            if chars[start..i]
                .iter()
                .copied()
                .map(|c| c.to_ascii_uppercase())
                .eq("OVER".chars())
            {
                return Ok(true);
            }
        } else {
            i += 1;
        }
    }
    Ok(false)
}

fn wrapper(prefix: String, suffix: String) -> (String, String) {
    (prefix, format!("\n) AS __bq_pipe{suffix}"))
}

fn rewrite_top(sql: &str, recursion_depth: usize) -> Result<Cow<'_, str>, &'static str> {
    crate::cancellation::check()?;
    if !sql.contains("|>") {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut i = 0;
    let mut end = chars.len();
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = skip_comment(&chars, i)? {
            i = end;
        } else if chars[i] == '(' || chars[i] == '[' {
            depth += 1;
            i += 1;
        } else if chars[i] == ')' || chars[i] == ']' {
            depth = depth.saturating_sub(1);
            i += 1;
        } else if depth == 0 && chars[i] == '|' && chars.get(i + 1) == Some(&'>') {
            if parts.len() >= 64 {
                return Err("pipe stage limit exceeded");
            }
            parts.push(chars[start..i].iter().collect::<String>());
            i += 2;
            start = i;
        } else if depth == 0 && chars[i] == ';' {
            let mut tail = i + 1;
            while tail < chars.len() {
                if chars[tail].is_whitespace() {
                    tail += 1;
                } else if let Some(next) = skip_comment(&chars, tail)? {
                    tail = next;
                } else {
                    return Ok(Cow::Borrowed(sql));
                }
            }
            end = i;
            break;
        } else {
            i += 1;
        }
    }
    if parts.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    parts.push(chars[start..end].iter().collect());
    let first = parts[0].trim();
    let query = if first
        .get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("FROM"))
    {
        format!("SELECT * {first}")
    } else {
        String::from(first)
    };
    let mut wrappers = Vec::new();
    let mut recursive_aliases = Vec::new();
    let mut pipe_aliases: Vec<(usize, String)> = Vec::new();
    if let Some(alias) =
        initial_table_alias(first).or_else(|| implicit_table_alias(first, &parts[1..]))
    {
        pipe_aliases.push((0, alias.to_string()));
    }
    for (stage_index, part) in parts[1..].iter().enumerate() {
        let stage = part.trim();
        const MATCH_RECOGNIZE: &str = "MATCH_RECOGNIZE";
        let keyword_len = MATCH_RECOGNIZE.len();
        if stage
            .get(..keyword_len)
            .is_some_and(|s| s.eq_ignore_ascii_case(MATCH_RECOGNIZE))
            && stage
                .as_bytes()
                .get(keyword_len)
                .is_none_or(|c| *c == b'(' || c.is_ascii_whitespace())
        {
            let (prefix, suffix) = super::match_recognize::wrap(&stage[keyword_len..])?;
            wrappers.push((prefix, suffix));
            continue;
        }
        let end = stage
            .find(|c: char| c.is_whitespace() || c == '(')
            .unwrap_or(stage.len());
        let (kind, rest) = stage.split_at(end);
        let rest = rest.trim();
        if kind.eq_ignore_ascii_case("DISTINCT") && rest.is_empty() {
            wrappers.push(wrapper(
                String::from("SELECT DISTINCT * FROM ("),
                String::new(),
            ));
            continue;
        }
        if rest.is_empty() {
            return Ok(Cow::Borrowed(sql));
        }
        if kind.eq_ignore_ascii_case("WITH") {
            let definitions = pipe_with_definitions(rest)?;
            let carried_alias = pipe_aliases
                .iter()
                .rev()
                .find(|(index, _)| *index == wrappers.len())
                .map(|(_, alias)| alias.clone());
            let (outer, input) =
                split_initial_with(&query)?.unwrap_or_else(|| (String::new(), query));
            let prior = render(input, wrappers, recursive_aliases, pipe_aliases);
            let mut scope = "__bq_pipe_scope".to_string();
            let lower = sql.to_ascii_lowercase();
            while lower.contains(&scope) {
                scope.push('_');
            }
            let remaining = parts[stage_index + 2..]
                .iter()
                .map(|s| format!(" |> {s}"))
                .collect::<String>();
            let alias_stage =
                carried_alias.map_or_else(String::new, |alias| format!(" |> AS {alias}"));
            let following = format!("FROM {scope}{alias_stage}{remaining}");
            let following = if remaining.is_empty() {
                format!("SELECT * FROM {scope}")
            } else {
                nested(&following, recursion_depth + 1)?.into_owned()
            };
            let scoped = format!(
                "WITH {scope} AS ({prior}\n), {definitions} SELECT * FROM ({following}\n) AS __bq_pipe_scoped"
            );
            return Ok(Cow::Owned(if outer.is_empty() {
                scoped
            } else {
                format!("{outer} SELECT * FROM ({scoped}) AS __bq_pipe_outer")
            }));
        }
        if kind.eq_ignore_ascii_case("AS") {
            if !super::valid_struct_alias(rest) {
                return Err("invalid pipe alias");
            }
            if let Some((index, alias)) = pipe_aliases.last_mut()
                && *index == wrappers.len()
            {
                *alias = rest.to_string();
            } else {
                pipe_aliases.push((wrappers.len(), rest.to_string()));
            }
        } else if kind.eq_ignore_ascii_case("UNPIVOT") {
            wrappers.push((String::from("SELECT * FROM ("), format!("\n) {stage}\n")));
        } else if kind.eq_ignore_ascii_case("PIVOT") || kind.eq_ignore_ascii_case("TABLESAMPLE") {
            wrappers.push(wrapper(
                String::from("SELECT * FROM ("),
                format!(" {stage}\n"),
            ));
        } else if kind.eq_ignore_ascii_case("ASSERT") {
            let chars: Vec<char> = format!("({rest})").chars().collect();
            let (items, _) = crate::lexer::function_args(&chars, 0)?;
            let (condition, payload) = items.split_first().ok_or("invalid pipe assertion")?;
            if condition.trim().is_empty() {
                return Err("invalid pipe assertion");
            }
            let condition = if condition.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS BOOL)"
            } else {
                condition
            };
            let message = if payload.is_empty() {
                "'Assertion failed'".to_string()
            } else {
                let args: Vec<String> = payload
                    .iter()
                    .map(|value| format!("COALESCE(CAST(({value}) AS STRING), 'NULL')"))
                    .collect();
                format!("CONCAT('Assertion failed: ', {})", args.join(", ' ', "))
            };
            // The limits preserve the filters on either side of the assertion.
            wrappers.push((
                String::from("WITH __bq_assert_input AS MATERIALIZED (SELECT * FROM ("),
                format!(") AS __bq_pipe LIMIT 9223372036854775807), __bq_assert AS MATERIALIZED (SELECT * FROM __bq_assert_input WHERE CASE WHEN TYPEOF({condition}) <> 'BOOL' THEN ERROR('assertion requires a boolean') WHEN ({condition}) IS TRUE THEN TRUE ELSE ERROR({message}) END LIMIT 9223372036854775807) SELECT * FROM __bq_assert"),
            ));
        } else if kind.eq_ignore_ascii_case("RECURSIVE") {
            let (union, rest) = super::split_keyword(rest);
            let (mode, rest) = super::split_keyword(rest);
            if !union.eq_ignore_ascii_case("UNION")
                || !(mode.eq_ignore_ascii_case("ALL") || mode.eq_ignore_ascii_case("DISTINCT"))
            {
                return Ok(Cow::Borrowed(sql));
            }
            let rest = rest.trim();
            if !rest.starts_with('(') {
                return Ok(Cow::Borrowed(sql));
            }
            let chars: Vec<char> = rest.chars().collect();
            let end = crate::lexer::parenthesis_end(&chars, 0)?;
            let operand: String = chars[1..end - 1].iter().collect();
            let tail: String = chars[end..].iter().collect();
            let tail = tail.trim();
            let alias = if tail.is_empty() {
                "__bq_recursive"
            } else {
                let (keyword, name) = super::split_keyword(tail);
                if !keyword.eq_ignore_ascii_case("AS") || !super::valid_struct_alias(name.trim()) {
                    return Err("invalid recursive pipe alias");
                }
                name.trim()
            };
            let recursive = if operand.trim_start().starts_with("|>") {
                format!("FROM {alias} {operand}")
            } else {
                operand
            };
            let recursive = nested(&recursive, recursion_depth + 1)?;
            let recursive = recursive.trim();
            let recursive = if recursive
                .get(..4)
                .is_some_and(|s| s.eq_ignore_ascii_case("FROM"))
            {
                format!("SELECT * {recursive}")
            } else {
                recursive.to_string()
            };
            let mode = if mode.eq_ignore_ascii_case("DISTINCT") {
                ""
            } else {
                " ALL"
            };
            if !tail.is_empty() {
                recursive_aliases.push((wrappers.len(), alias.to_string()));
            }
            wrappers.push((
                format!("WITH RECURSIVE {alias} AS ("),
                format!(" UNION{mode} ({recursive})) SELECT * FROM {alias}"),
            ));
        } else if kind.eq_ignore_ascii_case("AGGREGATE") {
            let ordered = super::clause(rest, "GROUP AND ORDER BY");
            let grouped = ordered.or_else(|| super::clause(rest, "GROUP BY"));
            let (aggregates, groups) = grouped.unwrap_or((rest, ""));
            let mut keys = Vec::new();
            let mut ordering = Vec::new();
            if !groups.is_empty() {
                let chars: Vec<char> = format!("({groups})").chars().collect();
                let (items, _) = crate::lexer::function_args(&chars, 0)?;
                for (i, item) in items.iter().enumerate() {
                    let (key, suffix) = order_suffix(item);
                    if key.is_empty() {
                        return Err("invalid pipe grouping");
                    }
                    keys.push(key.to_string());
                    if ordered.is_some() || !suffix.is_empty() {
                        ordering.push(format!("{}{suffix}", i + 1));
                    }
                }
            }
            let mut projection = keys.join(", ");
            if !aggregates.is_empty() {
                let chars: Vec<char> = format!("({aggregates})").chars().collect();
                let (items, _) = crate::lexer::function_args(&chars, 0)?;
                for (i, item) in items.iter().enumerate() {
                    let (aggregate, suffix) = order_suffix(item);
                    if aggregate.is_empty() {
                        return Err("invalid pipe aggregate");
                    }
                    if !projection.is_empty() {
                        projection.push_str(", ");
                    }
                    projection.push_str(aggregate);
                    if !suffix.is_empty() {
                        ordering.push(format!("{}{suffix}", keys.len() + i + 1));
                    }
                }
            }
            if projection.is_empty() {
                return Err("empty pipe aggregate");
            }
            let mut suffix = if keys.is_empty() {
                String::new()
            } else {
                let positions: Vec<String> = (1..=keys.len()).map(|i| format!("{i}")).collect();
                format!(" GROUP BY {}", positions.join(", "))
            };
            if !ordering.is_empty() {
                suffix.push_str(&format!(" ORDER BY {}", ordering.join(", ")));
            }
            wrappers.push(wrapper(format!("SELECT {projection} FROM ("), suffix));
        } else if kind.eq_ignore_ascii_case("SET") {
            let chars: Vec<char> = format!("({rest})").chars().collect();
            let (assignments, _) = crate::lexer::function_args(&chars, 0)?;
            let mut replacements = Vec::new();
            for assignment in assignments {
                let Some((name, expression)) = assignment.split_once('=') else {
                    return Err("invalid pipe assignment");
                };
                let name = name.trim();
                let expression = expression.trim();
                if name.is_empty()
                    || expression.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '`')
                {
                    return Err("invalid pipe assignment");
                }
                replacements.push(format!("{expression} AS {name}"));
            }
            wrappers.push(wrapper(
                format!("SELECT * REPLACE ({}) FROM (", replacements.join(", ")),
                String::new(),
            ));
        } else if kind.eq_ignore_ascii_case("UNION")
            || kind.eq_ignore_ascii_case("INTERSECT")
            || kind.eq_ignore_ascii_case("EXCEPT")
        {
            let mode_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let (mode, operands) = rest.split_at(mode_end);
            if !mode.eq_ignore_ascii_case("ALL") && !mode.eq_ignore_ascii_case("DISTINCT") {
                return Ok(Cow::Borrowed(sql));
            }
            let operands = operands.trim();
            let (first, rest) = super::split_keyword(operands);
            let (modifier, operands) = if first.eq_ignore_ascii_case("BY") {
                let (name, tail) = super::split_keyword(rest);
                if !name.eq_ignore_ascii_case("NAME") {
                    return Ok(Cow::Borrowed(sql));
                }
                (" BY NAME", tail)
            } else {
                ("", operands)
            };
            let chars: Vec<char> = operands.trim().chars().collect();
            let mut position = 0;
            let mut suffix = String::new();
            while position < chars.len() {
                while chars.get(position).is_some_and(|c| c.is_whitespace()) {
                    position += 1;
                }
                if position == chars.len() {
                    break;
                }
                if chars[position] != '(' {
                    return Ok(Cow::Borrowed(sql));
                }
                let end = crate::lexer::parenthesis_end(&chars, position)?;
                let operand: String = chars[position + 1..end - 1].iter().collect();
                let operand = operand.trim();
                let prefix = if operand
                    .get(..4)
                    .is_some_and(|s| s.eq_ignore_ascii_case("FROM"))
                {
                    "SELECT * "
                } else {
                    ""
                };
                suffix.push_str(&format!(" {kind} {mode}{modifier} ({prefix}{operand})"));
                position = end;
                while chars.get(position).is_some_and(|c| c.is_whitespace()) {
                    position += 1;
                }
                if position < chars.len() {
                    if chars[position] != ',' {
                        return Ok(Cow::Borrowed(sql));
                    }
                    position += 1;
                }
            }
            if suffix.is_empty() {
                return Ok(Cow::Borrowed(sql));
            }
            wrappers.push(wrapper(String::from("SELECT * FROM ("), suffix));
        } else if kind.eq_ignore_ascii_case("WINDOW") {
            wrappers.push(wrapper(format!("SELECT *, {rest} FROM ("), String::new()));
        } else if kind.eq_ignore_ascii_case("SELECT") || kind.eq_ignore_ascii_case("EXTEND") {
            let (projection, window) =
                if let Some((projection, window)) = super::clause(rest, "WINDOW") {
                    (
                        named_window_references(projection, window)?,
                        format!(" WINDOW {window}\n"),
                    )
                } else {
                    (rest.to_string(), String::new())
                };
            let prefix = if kind.eq_ignore_ascii_case("EXTEND") {
                "*, "
            } else {
                ""
            };
            wrappers.push(wrapper(
                format!("SELECT {prefix}{projection}\nFROM ("),
                window,
            ));
        } else if kind.eq_ignore_ascii_case("DROP") {
            wrappers.push(wrapper(
                format!("SELECT * EXCLUDE ({rest}\n) FROM ("),
                String::new(),
            ));
        } else if kind.eq_ignore_ascii_case("RENAME") {
            wrappers.push(wrapper(
                format!("SELECT * RENAME ({rest}\n) FROM ("),
                String::new(),
            ));
        } else if kind.eq_ignore_ascii_case("WHERE") {
            let chars: Vec<char> = rest.chars().collect();
            let analytic = contains_window_expression(&chars, 0)?;
            let clause = if analytic { "QUALIFY" } else { "WHERE" };
            wrappers.push(wrapper(
                String::from("SELECT * FROM ("),
                format!(" {clause} {rest}\n"),
            ));
        } else if kind.eq_ignore_ascii_case("JOIN")
            || kind.eq_ignore_ascii_case("ORDER")
            || kind.eq_ignore_ascii_case("LIMIT")
            || ((kind.eq_ignore_ascii_case("LEFT")
                || kind.eq_ignore_ascii_case("INNER")
                || kind.eq_ignore_ascii_case("CROSS")
                || kind.eq_ignore_ascii_case("FULL"))
                && rest
                    .get(..4)
                    .is_some_and(|s| s.eq_ignore_ascii_case("JOIN")))
        {
            wrappers.push(wrapper(
                String::from("SELECT * FROM ("),
                format!(" {stage}\n"),
            ));
        } else {
            return Ok(Cow::Borrowed(sql));
        }
    }
    Ok(Cow::Owned(render(
        query,
        wrappers,
        recursive_aliases,
        pipe_aliases,
    )))
}

fn render(
    query: String,
    mut wrappers: Vec<(String, String)>,
    recursive_aliases: Vec<(usize, String)>,
    pipe_aliases: Vec<(usize, String)>,
) -> String {
    for (index, alias) in recursive_aliases {
        if let Some((_, suffix)) = wrappers.get_mut(index + 1)
            && let Some(rest) = suffix.strip_prefix("\n) AS __bq_pipe")
        {
            *suffix = format!("\n) AS {alias}{rest}");
        }
    }
    for (index, alias) in pipe_aliases {
        if let Some((_, suffix)) = wrappers.get_mut(index)
            && let Some(rest) = suffix.strip_prefix("\n) AS __bq_pipe")
        {
            *suffix = format!("\n) AS {alias}{rest}");
        }
    }
    let mut output = String::new();
    for (prefix, _) in wrappers.iter().rev() {
        output.push_str(prefix);
    }
    output.push_str(&query);
    for (_, suffix) in wrappers {
        output.push_str(&suffix);
    }
    output
}
