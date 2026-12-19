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
    for part in &parts[1..] {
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
        let end = stage.find(char::is_whitespace).unwrap_or(stage.len());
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
        if kind.eq_ignore_ascii_case("ASSERT") {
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
                    let upper = item.to_ascii_uppercase();
                    let (key, direction) = if upper.ends_with(" DESC") {
                        (item[..item.len() - 5].trim_end(), " DESC")
                    } else if upper.ends_with(" ASC") {
                        (item[..item.len() - 4].trim_end(), " ASC")
                    } else {
                        (item.as_str(), "")
                    };
                    if key.is_empty() {
                        return Err("invalid pipe grouping");
                    }
                    keys.push(key.to_string());
                    ordering.push(format!("{}{direction}", i + 1));
                }
            }
            let mut projection = keys.join(", ");
            if !aggregates.is_empty() {
                if !projection.is_empty() {
                    projection.push_str(", ");
                }
                projection.push_str(aggregates);
            }
            if projection.is_empty() {
                return Err("empty pipe aggregate");
            }
            let mut suffix = String::new();
            if !keys.is_empty() {
                let positions: Vec<String> = (1..=keys.len()).map(|i| format!("{i}")).collect();
                suffix = format!(" GROUP BY {}", positions.join(", "));
                if ordered.is_some() {
                    suffix.push_str(&format!(" ORDER BY {}", ordering.join(", ")));
                }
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
                suffix.push_str(&format!(" {kind} {mode} ({prefix}{operand})"));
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
            let (projection, window) = super::clause(rest, "WINDOW")
                .map_or((rest, String::new()), |(projection, window)| {
                    (projection, format!(" WINDOW {window}\n"))
                });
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
            wrappers.push(wrapper(
                String::from("SELECT * FROM ("),
                format!(" WHERE {rest}\n"),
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
    for (index, alias) in recursive_aliases {
        if let Some((_, suffix)) = wrappers.get_mut(index + 1)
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
    Ok(Cow::Owned(output))
}
