use crate::{simple_operand_start, skip_comment, skip_quoted};
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(crate) fn rewrite(sql: String) -> Result<String, &'static str> {
    crate::cancellation::check()?;
    rewrite_float_order(rewrite_simple_cases(
        rewrite_like(rewrite_inner(
            rewrite_membership(rewrite_collated_group(sql)?)?,
            0,
        )?)?,
        0,
    )?)
}

fn rewrite_like(sql: String) -> Result<String, &'static str> {
    if !sql
        .as_bytes()
        .windows(4)
        .any(|word| word.eq_ignore_ascii_case(b"LIKE"))
    {
        return Ok(sql);
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated string")?;
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if chars.get(i..i + 4).is_some_and(|w| {
            w.iter()
                .zip(['L', 'I', 'K', 'E'])
                .all(|(a, b)| a.eq_ignore_ascii_case(&b))
        }) && (i == 0 || !chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_')
            && chars
                .get(i + 4)
                .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
        {
            let before = out.trim_end();
            let negated = before
                .get(before.len().saturating_sub(3)..)
                .is_some_and(|s| s.eq_ignore_ascii_case("NOT"))
                && before
                    .get(..before.len().saturating_sub(3))
                    .and_then(|s| s.chars().last())
                    .is_some_and(char::is_whitespace);
            let before = if negated {
                before[..before.len() - 3].trim_end()
            } else {
                before
            };
            if let Some(mut start) = simple_operand_start(before) {
                while start > 0 && before.as_bytes()[start - 1] == b'.' {
                    let Some(previous) = simple_operand_start(&before[..start - 1]) else {
                        break;
                    };
                    start = previous;
                }
                if before[..start].trim_end().ends_with("BLOB") {
                    let blob = before[..start].trim_end();
                    start = blob.len() - 4;
                }
                let mut next = i + 4;
                while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                    next += 1;
                }
                let mut end = operand_end(&chars, next).unwrap_or(next);
                let mut prefix_end = next;
                while prefix_end < next + 2
                    && chars.get(prefix_end).is_some_and(|c| {
                        c.eq_ignore_ascii_case(&'b') || c.eq_ignore_ascii_case(&'r')
                    })
                {
                    prefix_end += 1;
                }
                if prefix_end > next && matches!(chars.get(prefix_end), Some('\'' | '"')) {
                    end = skip_quoted(&chars, prefix_end).unwrap_or(end);
                }
                if chars.get(next..end).is_some_and(|part| {
                    part.iter().collect::<String>().eq_ignore_ascii_case("BLOB")
                }) {
                    let mut quoted = end;
                    while chars.get(quoted).is_some_and(|c| c.is_whitespace()) {
                        quoted += 1;
                    }
                    if matches!(chars.get(quoted), Some('\'' | '"')) {
                        end = skip_quoted(&chars, quoted).unwrap_or(end);
                    }
                }
                if end > next {
                    let mut suffix = end;
                    while chars.get(suffix).is_some_and(|c| c.is_whitespace()) {
                        suffix += 1;
                    }
                    let complex_right = chars
                        .get(suffix)
                        .is_some_and(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '|' | '&'));
                    let complex_left = before[..start]
                        .trim_end()
                        .chars()
                        .last()
                        .is_some_and(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '|' | '&'));
                    if complex_left || complex_right {
                        out.extend(chars[i..i + 4].iter());
                        i += 4;
                        continue;
                    }
                    let pattern: String = chars[next..end].iter().collect();
                    let value = before[start..].to_string();
                    let left = crate::functions::unwrap_collation(&value);
                    let right = crate::functions::unwrap_collation(&pattern);
                    let normalized =
                        |s: &str| s.trim().trim_matches(['\'', '"']).to_ascii_lowercase();
                    if let (Some((_, a)), Some((_, b))) = (&left, &right)
                        && !normalized(a).is_empty()
                        && !normalized(b).is_empty()
                        && normalized(a) != normalized(b)
                    {
                        return Err("Conflicting collations");
                    }
                    let spec = left
                        .as_ref()
                        .map(|v| &v.1)
                        .filter(|v| !normalized(v).is_empty())
                        .or_else(|| {
                            right
                                .as_ref()
                                .map(|v| &v.1)
                                .filter(|v| !normalized(v).is_empty())
                        });
                    let value = left.as_ref().map_or(value.as_str(), |v| &v.0);
                    let pattern = right.as_ref().map_or(pattern.as_str(), |v| &v.0);
                    let comparison = if let Some(spec) = spec.filter(|v| normalized(v) != "binary")
                    {
                        format!("bq_collated_like({value}, {pattern}, {spec})")
                    } else {
                        format!("bq_like({value}, {pattern})")
                    };
                    out.truncate(start);
                    out.push_str(&format!(
                        "{}{comparison}",
                        if negated { "NOT " } else { "" }
                    ));
                    i = end;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    Ok(out)
}

fn rewrite_simple_cases(sql: String, depth: usize) -> Result<String, &'static str> {
    crate::cancellation::check()?;
    if depth > 64 {
        return Err("CASE nesting limit exceeded");
    }
    if !sql
        .as_bytes()
        .windows(4)
        .any(|word| word.eq_ignore_ascii_case(b"CASE"))
    {
        return Ok(sql);
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).unwrap_or(chars.len());
            out.extend(chars[i..end].iter());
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
            let word: String = chars[start..i].iter().collect();
            if word.eq_ignore_ascii_case("CASE")
                && let Some(end) = case_end(&chars, start)
            {
                let mut parts: Vec<(String, usize, usize)> = Vec::new();
                let mut pos = i;
                let mut nested = 0usize;
                let mut parens = 0usize;
                while pos < end {
                    if let Some(next) = skip_comment(&chars, pos)? {
                        pos = next;
                        continue;
                    }
                    if matches!(chars[pos], '\'' | '"' | '`') {
                        pos = skip_quoted(&chars, pos).unwrap_or(end);
                        continue;
                    }
                    if chars[pos] == '(' {
                        parens += 1;
                        pos += 1;
                        continue;
                    }
                    if chars[pos] == ')' {
                        parens = parens.saturating_sub(1);
                        pos += 1;
                        continue;
                    }
                    if chars[pos].is_ascii_alphabetic() || chars[pos] == '_' {
                        let begin = pos;
                        pos += 1;
                        while chars
                            .get(pos)
                            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
                        {
                            pos += 1;
                        }
                        let keyword: String = chars[begin..pos].iter().collect();
                        if parens == 0 {
                            if keyword.eq_ignore_ascii_case("CASE") {
                                nested += 1;
                            } else if keyword.eq_ignore_ascii_case("END") && nested > 0 {
                                nested -= 1;
                            } else if nested == 0
                                && ["WHEN", "THEN", "ELSE", "END"]
                                    .iter()
                                    .any(|word| keyword.eq_ignore_ascii_case(word))
                            {
                                parts.push((keyword.to_ascii_uppercase(), begin, pos));
                            }
                        }
                    } else {
                        pos += 1;
                    }
                }
                if parts.first().is_some_and(|part| part.0 == "WHEN") {
                    let operand: String = chars[i..parts[0].1].iter().collect();
                    if !operand.trim().is_empty() {
                        let collated_operand = crate::functions::unwrap_collation(&operand);
                        let mut collation = collated_operand.as_ref().map(|v| v.1.clone());
                        for pair in parts.windows(2) {
                            if pair[0].0 != "WHEN" || pair[1].0 != "THEN" {
                                continue;
                            }
                            let condition: String = chars[pair[0].2..pair[1].1].iter().collect();
                            if let Some((_, spec)) = crate::functions::unwrap_collation(&condition)
                            {
                                if collation
                                    .as_ref()
                                    .is_some_and(|s| !s.trim().eq_ignore_ascii_case(spec.trim()))
                                {
                                    return Err("Conflicting collations");
                                }
                                collation = Some(spec);
                            }
                        }
                        let operand = collated_operand
                            .as_ref()
                            .map_or(operand.as_str(), |v| v.0.as_str());
                        let operand = rewrite_simple_cases(operand.to_string(), depth + 1)?;
                        let mut result = format!(
                            "list_extract(list_transform([{operand}], lambda __bq_case_value: CASE"
                        );
                        let mut p = 0;
                        while p + 1 < parts.len()
                            && parts[p].0 == "WHEN"
                            && parts[p + 1].0 == "THEN"
                        {
                            let condition: String =
                                chars[parts[p].2..parts[p + 1].1].iter().collect();
                            let branch_end = parts.get(p + 2).map_or(end - 3, |part| part.1);
                            let branch: String = chars[parts[p + 1].2..branch_end].iter().collect();
                            let condition = if let Some(spec) = &collation {
                                let condition_collation =
                                    crate::functions::unwrap_collation(&condition);
                                if let Some((_, other)) = &condition_collation
                                    && !other.trim().eq_ignore_ascii_case(spec.trim())
                                {
                                    return Err("Conflicting collations");
                                }
                                let condition = condition_collation
                                    .as_ref()
                                    .map_or(condition.as_str(), |v| v.0.as_str());
                                let condition =
                                    rewrite_simple_cases(condition.to_string(), depth + 1)?;
                                format!("bq_collation_key(({condition}), {spec})")
                            } else {
                                rewrite_simple_cases(condition, depth + 1)?
                            };
                            let branch = rewrite_simple_cases(branch, depth + 1)?;
                            let case_value = collation.as_ref().map_or_else(
                                || "__bq_case_value".to_string(),
                                |spec| format!("bq_collation_key(__bq_case_value, {spec})"),
                            );
                            result.push_str(&format!(
                                " WHEN bq_internal.`eq`({case_value}, ({condition})) THEN {branch}"
                            ));
                            p += 2;
                        }
                        if parts.get(p).is_some_and(|part| part.0 == "ELSE") {
                            let branch_end = parts.get(p + 1).map_or(end - 3, |part| part.1);
                            let branch: String = chars[parts[p].2..branch_end].iter().collect();
                            result.push_str(&format!(
                                " ELSE {}",
                                rewrite_simple_cases(branch, depth + 1)?
                            ));
                            p += 1;
                        }
                        if parts.get(p).is_some_and(|part| part.0 == "END") {
                            result.push_str(" END), 1)");
                            out.push_str(&result);
                            i = end;
                            continue;
                        }
                    }
                }
            }
            out.push_str(&word);
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(out)
}

fn rewrite_float_order(sql: String) -> Result<String, &'static str> {
    crate::cancellation::check()?;
    if !crate::first_keyword(&sql).eq_ignore_ascii_case("SELECT") {
        return Ok(sql);
    }
    let upper = sql.to_ascii_uppercase();
    if upper.contains("GROUP BY ALL")
        || (upper.matches("SELECT").count() > 1 && !upper.contains("SELECT DISTINCT"))
        || upper.contains("BIG_CAST")
        || upper.contains("__BQ_BIGNUMERIC")
    {
        return Ok(sql);
    }
    if let Some(from) = top_level_keyword_end(&sql, "FROM")? {
        let Some(select) = top_level_keyword_end(&sql, "SELECT")? else {
            return Ok(sql);
        };
        if select > from - 4 {
            return Ok(sql);
        }
        let projection = &sql[select..from - 4];
        let simple = projection.split(',').all(|item| {
            let words: Vec<_> = item.split_whitespace().collect();
            matches!(words.as_slice(), [name] | [name, _, _] if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        });
        if simple {
            return Ok(sql);
        }
    }
    let Some(order) = top_level_keyword_end(&sql, "ORDER")? else {
        return Ok(sql);
    };
    let tail = &sql[order..];
    let trimmed = tail.trim_start();
    if !trimmed
        .get(..2)
        .is_some_and(|s| s.eq_ignore_ascii_case("BY"))
    {
        return Ok(sql);
    }
    let start = order + tail.len() - trimmed.len() + 2;
    let order_tail = &sql[start..];
    let mut end = ["LIMIT", "OFFSET", "QUALIFY"]
        .into_iter()
        .filter_map(|word| {
            top_level_keyword_end(order_tail, word)
                .ok()
                .flatten()
                .map(|p| p - word.len())
        })
        .min()
        .unwrap_or(order_tail.len());
    let chars: Vec<char> = order_tail.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            i = crate::lexer::skip_quoted(&chars, i).ok_or("unterminated quote")?;
        } else if let Some(next) = crate::lexer::skip_comment(&chars, i)? {
            if next == chars.len() && (chars[i] == '#' || chars[i..].starts_with(&['-', '-'])) {
                end = end.min(chars[..i].iter().map(|c| c.len_utf8()).sum());
                break;
            }
            i = next;
        } else {
            i += 1;
        }
    }
    let wrapped = format!("({})", &order_tail[..end]);
    let chars: Vec<char> = wrapped.chars().collect();
    let (items, _) = crate::function_args(&chars, 0)?;
    let aliases = if upper.contains("GROUP BY") {
        if let Some((_, select)) = crate::clause(&sql, "SELECT") {
            if let Some((projection, _)) = crate::clause(select, "FROM") {
                crate::group_alias::aliases(projection)?
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let mut wrap = false;
    let mut output_names_only = true;
    let mut rewritten = Vec::new();
    for item in items {
        let words: Vec<_> = item.split_whitespace().collect();
        let Some(name) = words.first() else {
            return Ok(sql);
        };
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
            || name
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphabetic() && c != '_')
        {
            return Ok(sql);
        }
        let mut direction = "ASC";
        let mut nulls = None;
        let mut i = 1;
        if words
            .get(i)
            .is_some_and(|s| s.eq_ignore_ascii_case("ASC") || s.eq_ignore_ascii_case("DESC"))
        {
            direction = if words[i].eq_ignore_ascii_case("DESC") {
                "DESC"
            } else {
                "ASC"
            };
            i += 1;
        }
        if words
            .get(i)
            .is_some_and(|s| s.eq_ignore_ascii_case("NULLS"))
            && words
                .get(i + 1)
                .is_some_and(|s| s.eq_ignore_ascii_case("FIRST") || s.eq_ignore_ascii_case("LAST"))
        {
            nulls = Some(if words[i + 1].eq_ignore_ascii_case("FIRST") {
                "FIRST"
            } else {
                "LAST"
            });
            i += 2;
        }
        if i != words.len() {
            return Ok(sql);
        }
        let nulls = nulls.unwrap_or(if direction == "ASC" { "FIRST" } else { "LAST" });
        let matching: Vec<_> = aliases
            .iter()
            .filter(|(alias, _, _)| alias.eq_ignore_ascii_case(name))
            .collect();
        output_names_only &= matching.len() == 1;
        if let [(_, expr, _)] = matching.as_slice() {
            wrap |= expr
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|part| part.eq_ignore_ascii_case(name));
        }
        rewritten.push(format!("CASE WHEN {name} IS NULL THEN NULL WHEN typeof({name}) IN ('FLOAT','DOUBLE') AND isnan(TRY_CAST({name} AS DOUBLE)) THEN 0 ELSE 1 END {direction} NULLS {nulls}, {item}"));
    }
    if wrap && output_names_only {
        let inner = sql[..order - "ORDER".len()].trim_end();
        return Ok(format!(
            "SELECT * FROM ({inner}) AS __bq_ordered ORDER BY {}\n{}",
            rewritten.join(", "),
            &order_tail[end..]
        ));
    }
    Ok(format!(
        "{} {}\n{}",
        &sql[..start],
        rewritten.join(", "),
        &order_tail[end..]
    ))
}

fn rewrite_collated_group(sql: String) -> Result<String, &'static str> {
    crate::cancellation::check()?;
    let Some(group) = top_level_keyword_end(&sql, "GROUP")? else {
        return Ok(sql);
    };
    let tail = &sql[group..];
    let trimmed = tail.trim_start();
    if !trimmed
        .get(..2)
        .is_some_and(|v| v.eq_ignore_ascii_case("BY"))
    {
        return Ok(sql);
    }
    let prefix_len = group + tail.len() - trimmed.len() + 2;
    let group_tail = &sql[prefix_len..];
    let group_expr = group_tail.trim_start();
    if !group_expr
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("COLLATE"))
    {
        return Ok(sql);
    }
    let chars: Vec<char> = group_expr.chars().collect();
    let Some(open) = chars.iter().position(|c| *c == '(') else {
        return Ok(sql);
    };
    let (_, end) = crate::function_args(&chars, open)?;
    let original: String = chars[..end].iter().collect();
    let Some((value, spec)) = crate::functions::unwrap_collation(&original) else {
        return Ok(sql);
    };
    let Some(from) = top_level_keyword_end(&sql, "FROM")? else {
        return Ok(sql);
    };
    if !sql.trim_start().to_ascii_uppercase().starts_with("SELECT ") || from >= group {
        return Ok(sql);
    }
    let select_start = sql.to_ascii_uppercase().find("SELECT").unwrap() + 6;
    let from_start = from - 4;
    let projection = format!("({})", &sql[select_start..from_start]);
    let projection_chars: Vec<char> = projection.chars().collect();
    let (items, _) = crate::function_args(&projection_chars, 0)?;
    let mut rewritten = Vec::with_capacity(items.len());
    for item in items {
        let (expr, alias) = crate::clause(&item, "AS")
            .map_or((item.trim(), None), |(a, b)| (a.trim(), Some(b.trim())));
        if crate::functions::unwrap_collation(expr).is_some_and(|(v, s)| v == value && s == spec) {
            rewritten.push(format!(
                "ANY_VALUE({value}){}",
                alias.map_or_else(String::new, |a| format!(" AS {a}"))
            ));
        } else {
            rewritten.push(item);
        }
    }
    let whitespace = group_tail.len() - group_expr.len();
    let consumed: usize = chars[..end].iter().map(|c| c.len_utf8()).sum();
    Ok(format!(
        "{} {} {}{}{}bq_collation_key({value}, {spec}){}",
        &sql[..select_start],
        rewritten.join(", "),
        &sql[from_start..prefix_len],
        &group_tail[..whitespace],
        "",
        &group_expr[consumed..]
    ))
}

fn rewrite_inner(sql: String, depth: usize) -> Result<String, &'static str> {
    crate::cancellation::check()?;
    if depth > 64 {
        return Err("comparison nesting limit exceeded");
    }
    if !sql.bytes().any(|c| matches!(c, b'=' | b'<' | b'>')) {
        return Ok(sql);
    }
    let first = crate::first_keyword(&sql);
    if first.eq_ignore_ascii_case("UPDATE") || first.eq_ignore_ascii_case("DELETE") {
        if let Some(where_end) = top_level_keyword_end(&sql, "WHERE")? {
            let rewritten = rewrite_inner(format!("SELECT {}", &sql[where_end..]), depth + 1)?;
            return Ok(format!("{}{}", &sql[..where_end], &rewritten[7..]));
        }
        return Ok(sql);
    }
    if first.eq_ignore_ascii_case("INSERT") {
        if let Some(select_end) = top_level_keyword_end(&sql, "SELECT")? {
            let select_start = select_end - "SELECT".len();
            let rewritten = rewrite_inner(sql[select_start..].to_string(), depth + 1)?;
            return Ok(format!("{}{rewritten}", &sql[..select_start]));
        }
        return Ok(sql);
    }
    if !first.eq_ignore_ascii_case("SELECT") && !first.eq_ignore_ascii_case("WITH") {
        return Ok(sql);
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut aliases = None;
    let having_aliases = aggregate_aliases(&sql)?;
    let mut aliases_checked = false;
    let mut out = String::new();
    let mut i = 0;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        let c = chars[i];
        if !aliases_checked
            && (c == 'Q' || c == 'q')
            && chars.get(i..i + 7).is_some_and(|w| {
                w.iter()
                    .zip("QUALIFY".chars())
                    .all(|(a, b)| a.eq_ignore_ascii_case(&b))
            })
            && (i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_'))
            && chars
                .get(i + 7)
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == '_'))
        {
            aliases = window_aliases(&sql)?;
            aliases_checked = true;
        }
        if matches!(c, '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).unwrap_or(chars.len());
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if c == '<'
            && is_type_constructor(&out)
            && let Some(end) = type_end(&chars, i)
        {
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        let (op, width, negate) = match (c, chars.get(i + 1)) {
            ('!', Some('=')) | ('<', Some('>')) => ("eq", 2, true),
            ('<', Some('=')) => ("le", 2, false),
            ('>', Some('=')) => ("ge", 2, false),
            ('=', _) if !out.ends_with(':') => ("eq", 1, false),
            ('<', Some('<')) | ('>', Some('>')) => {
                out.push(c);
                out.push(c);
                i += 2;
                continue;
            }
            ('<', _) => ("lt", 1, false),
            ('>', _) => ("gt", 1, false),
            _ => {
                out.push(c);
                i += 1;
                continue;
            }
        };
        let left = out.trim_end();
        let Some(mut start) =
            simple_operand_start(left).or_else(|| left.ends_with('?').then(|| left.len() - 1))
        else {
            out.push(c);
            i += 1;
            continue;
        };
        if left[start..].eq_ignore_ascii_case("END")
            && let Some(case_start) = preceding_case_start(left)
        {
            start = case_start;
        }
        while start > 0 && left.as_bytes()[start - 1] == b'.' {
            let prefix = &left[..start - 1];
            let Some(previous) = simple_operand_start(prefix) else {
                break;
            };
            start = previous;
        }
        if left[..start]
            .trim_end()
            .get(left[..start].trim_end().len().saturating_sub(4)..)
            .is_some_and(|s| s.eq_ignore_ascii_case("JSON"))
        {
            let prefix = left[..start].trim_end();
            let pos = prefix.len() - 4;
            if pos == 0 || !prefix.as_bytes()[pos - 1].is_ascii_alphanumeric() {
                start = pos;
            }
        }
        let mut right = i + width;
        while chars.get(right).is_some_and(|c| c.is_whitespace()) {
            right += 1;
        }
        let right_case_end = case_end(&chars, right);
        let Some(end) = right_case_end.or_else(|| operand_end(&chars, right)) else {
            out.push(c);
            i += 1;
            continue;
        };
        let mut end = end;
        if chars[right..end]
            .iter()
            .collect::<String>()
            .eq_ignore_ascii_case("JSON")
        {
            let mut next = end;
            while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                next += 1;
            }
            if matches!(chars.get(next), Some('\'') | Some('"')) {
                end = skip_quoted(&chars, next).unwrap_or(chars.len());
            }
        }
        let rhs_continues = chars[end..]
            .iter()
            .find(|c| !c.is_whitespace())
            .is_some_and(|c| matches!(c, '+' | '-' | '*' | '/' | '%'));
        let before = left[..start].trim_end();
        if let Some(operator) = before
            .chars()
            .last()
            .filter(|c| matches!(c, '+' | '-' | '*' | '/'))
        {
            let prefix = before[..before.len() - 1].trim_end();
            if let Some(mut begin) = simple_operand_start(prefix) {
                while begin > 0 && prefix.as_bytes()[begin - 1] == b'.' {
                    let Some(previous) = simple_operand_start(&prefix[..begin - 1]) else {
                        break;
                    };
                    begin = previous;
                }
                let first = &prefix[begin..];
                if first.contains("big_cast")
                    && !rhs_continues
                    && !prefix[..begin]
                        .trim_end()
                        .ends_with(['+', '-', '*', '/', '%'])
                {
                    let second = &left[start..];
                    let rhs: String = chars[right..end].iter().collect();
                    let expression = format!(
                        "bq_internal.`{op}`(bq_internal.`{operator}`({first}, {second}), {rhs})"
                    );
                    out.truncate(begin);
                    if negate {
                        out.push_str("NOT ");
                    }
                    out.push_str(&expression);
                    i = end;
                    continue;
                }
            }
        }
        if left[..start]
            .trim_end()
            .ends_with(['+', '-', '*', '/', '%', '.'])
            || rhs_continues
        {
            out.extend(chars[i..i + width].iter());
            i += width;
            continue;
        }
        let lhs = left[start..].to_string();
        let mut rhs: String = chars[right..end].iter().collect();
        if right_case_end.is_some() || rhs.starts_with('(') {
            rhs = rewrite_inner(format!("SELECT {rhs}"), depth + 1)?[7..].to_string();
        }
        let left_prefix = left[..start]
            .trim_end()
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");
        if keyword(&rhs)
            || left_prefix.eq_ignore_ascii_case("OVER")
            || lhs
                .get(..5)
                .is_some_and(|s| s.eq_ignore_ascii_case("OVER("))
            || (known_integer_function(&lhs) && numeric_literal(&rhs))
            || (known_integer_function(&rhs) && numeric_literal(&lhs))
            || lhs.eq_ignore_ascii_case("END")
            || (lhs.starts_with(['\'', '"']) && keyword(left_prefix))
        {
            out.extend(chars[i..i + width].iter());
            i += width;
            continue;
        }
        let stat_kind = |value: &str| {
            let upper = value.to_ascii_uppercase();
            let floating_stat = upper.contains("COVAR_POP(")
                || upper.contains("COVAR_SAMP(")
                || crate::stat_aggregation::has_checked_binary(&upper)
                || upper.contains("CORR(")
                || (upper.contains("BIG_SUM")
                    && upper.contains("LAMBDA BQ_VALUES")
                    && upper.contains(" AS DOUBLE)"));
            let typed = floating_stat
                || value.contains("lambda bq_values")
                    && [
                        "STDDEV_SAMP(",
                        "STDDEV_SAMP_CHECKED",
                        "STDDEV_POP_CHECKED",
                        "CORR(",
                        "APPROX_COUNT_DISTINCT(",
                        "VARIANCE_POP",
                        "VARIANCE_SAMP_CHECKED",
                    ]
                    .iter()
                    .any(|name| upper.contains(name));
            (typed, floating_stat)
        };
        let (left_stat, left_floating_stat) = stat_kind(&lhs);
        let (right_stat, right_floating_stat) = stat_kind(&rhs);
        if (left_stat && numeric_literal(&rhs)) || (right_stat && numeric_literal(&lhs)) {
            out.truncate(start);
            if negate {
                out.push_str("NOT ");
            }
            if left_floating_stat || right_floating_stat {
                out.push_str(&format!(
                    "bq_internal.`stat_{op}`(CAST({lhs} AS DOUBLE), CAST({rhs} AS DOUBLE))"
                ));
            } else {
                out.push_str(&format!("bq_internal.`stat_{op}`({lhs}, {rhs})"));
            }
            i = end;
            continue;
        }
        let is_window_alias = |value: &str| {
            aliases.as_ref().is_some_and(|(qualify, aliases)| {
                i >= *qualify
                    && aliases
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(value))
            }) || having_aliases.as_ref().is_some_and(|(having, aliases)| {
                i >= *having
                    && aliases
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(value))
            })
        };
        let aggregate =
            if numeric_literal(&rhs) && (aggregate_operand(&lhs) || is_window_alias(&lhs)) {
                Some((&lhs, &rhs, op))
            } else if numeric_literal(&lhs) && (aggregate_operand(&rhs) || is_window_alias(&rhs)) {
                Some((
                    &rhs,
                    &lhs,
                    match op {
                        "lt" => "gt",
                        "le" => "ge",
                        "gt" => "lt",
                        "ge" => "le",
                        _ => op,
                    },
                ))
            } else {
                None
            };
        if let Some((aggregate, literal, op)) = aggregate {
            out.truncate(start);
            if negate {
                out.push_str("NOT ");
            }
            out.push_str(&format!(
                "bq_internal.`aggregate_{op}`({aggregate}, {literal})"
            ));
            i = end;
            continue;
        }
        let left_collation = crate::functions::unwrap_collation(&lhs);
        let right_collation = crate::functions::unwrap_collation(&rhs);
        if left_collation.is_some() || right_collation.is_some() {
            if let (Some((_, a)), Some((_, b))) = (&left_collation, &right_collation)
                && !a.eq_ignore_ascii_case(b)
            {
                return Err("Conflicting collations");
            }
            let spec = &left_collation
                .as_ref()
                .or(right_collation.as_ref())
                .unwrap()
                .1;
            let left = left_collation.as_ref().map_or(lhs.as_str(), |(v, _)| v);
            let right = right_collation.as_ref().map_or(rhs.as_str(), |(v, _)| v);
            out.truncate(start);
            if negate {
                out.push_str("NOT ");
            }
            out.push_str(&format!("bq_internal.`{op}`(bq_collation_key({left}, {spec}), bq_collation_key({right}, {spec}))"));
            i = end;
            continue;
        }
        out.truncate(start);
        if negate {
            out.push_str("NOT ");
        }
        if op == "eq"
            && let Some(comparison) = compare_case(&lhs, &rhs).or_else(|| compare_case(&rhs, &lhs))
        {
            out.push_str(&comparison);
        } else if expensive_comparison_operand(&lhs) || expensive_comparison_operand(&rhs) {
            out.push_str(&format!("list_transform([struct_pack(a := {lhs}, b := {rhs})], lambda v: bq_internal.`{op}`(v.a, v.b))[1]"));
        } else {
            out.push_str(&format!("bq_internal.`{op}`({lhs}, {rhs})"));
        }
        i = end;
    }
    Ok(out)
}

fn expensive_comparison_operand(value: &str) -> bool {
    if !value
        .as_bytes()
        .windows(11)
        .any(|w| w.eq_ignore_ascii_case(b"ST_DISTANCE"))
        && !value
            .as_bytes()
            .windows(10)
            .any(|w| w.eq_ignore_ascii_case(b"ST_DWITHIN"))
    {
        return false;
    }
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if let Ok(Some(end)) = skip_comment(&chars, i) {
            i = end;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).unwrap_or(chars.len());
            continue;
        }
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let mut next = i;
            loop {
                while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                    next += 1;
                }
                if let Ok(Some(end)) = skip_comment(&chars, next) {
                    next = end;
                } else {
                    break;
                }
            }
            if (word.eq_ignore_ascii_case("ST_DISTANCE") || word.eq_ignore_ascii_case("ST_DWITHIN"))
                && chars.get(next) == Some(&'(')
            {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

// Comparing inside the branches avoids DuckDB merging STRUCT fields by name.
// Only duplicate a column reference, never a parameter or function call.
fn compare_case(case: &str, column: &str) -> Option<String> {
    if !case.get(..4)?.eq_ignore_ascii_case("CASE")
        || !column
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
        || !column.as_bytes().first()?.is_ascii_alphabetic()
    {
        return None;
    }
    let clause = |word| top_level_keyword_end(case, word).ok().flatten();
    let then = clause("THEN")?;
    let otherwise = clause("ELSE")?;
    let end = clause("END")?;
    if end != case.len() || top_level_keyword_end(&case[then..], "WHEN").ok()?.is_some() {
        return None;
    }
    let yes = case.get(then..otherwise.checked_sub(4)?)?;
    let no = case.get(otherwise..end.checked_sub(3)?)?;
    Some(format!(
        "{} bq_internal.`eq`({yes}, {column}) ELSE bq_internal.`eq`({no}, {column}) END",
        &case[..then]
    ))
}

pub(super) fn lower_lambda_between(predicate: &str, variable: &str) -> Option<String> {
    let (left, bounds) = crate::clause(predicate, "BETWEEN")?;
    if !left.trim().eq_ignore_ascii_case(variable) {
        return None;
    }
    let (low, high) = crate::clause(bounds, "AND")?;
    let atom = |value: &str| {
        let chars: Vec<char> = value.trim().chars().collect();
        operand_end(&chars, 0) == Some(chars.len())
    };
    if !atom(low) || !atom(high) {
        return None;
    }
    let coerce_literal = |value: &str| {
        let value = value.trim();
        let literal = value
            .strip_prefix("CAST(")
            .and_then(|v| v.strip_suffix(" AS DOUBLE)"));
        if literal.is_some_and(|v| v.trim().parse::<f64>().is_ok()) {
            format!(
                "(CASE WHEN typeof({variable}) = 'FLOAT' THEN CAST({value} AS FLOAT) ELSE {value} END)"
            )
        } else {
            value.to_string()
        }
    };
    let low = coerce_literal(low);
    let high = coerce_literal(high);
    Some(format!(
        "(bq_internal.`ge`({variable}, {low}) AND bq_internal.`le`({variable}, {high}))"
    ))
}

fn operand_end(chars: &[char], start: usize) -> Option<usize> {
    let c = *chars.get(start)?;
    if matches!(c, '\'' | '"') {
        return skip_quoted(chars, start);
    }
    if c.eq_ignore_ascii_case(&'b') || c.eq_ignore_ascii_case(&'r') {
        let mut end = start + 1;
        if chars.get(end).is_some_and(|next| {
            (c.eq_ignore_ascii_case(&'b') && next.eq_ignore_ascii_case(&'r'))
                || (c.eq_ignore_ascii_case(&'r') && next.eq_ignore_ascii_case(&'b'))
        }) {
            end += 1;
        }
        if matches!(chars.get(end), Some('\'' | '"')) {
            return skip_quoted(chars, end);
        }
    }
    if c == '(' {
        let mut depth = 1;
        let mut i = start + 1;
        while i < chars.len() {
            if let Some(end) = skip_comment(chars, i).ok()? {
                i = end;
                continue;
            }
            if matches!(chars[i], '\'' | '"' | '`') {
                i = skip_quoted(chars, i)?;
                continue;
            }
            if chars[i] == '(' {
                depth += 1;
            }
            if chars[i] == ')' {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            i += 1;
        }
        return None;
    }
    let mut i = if c == '`' {
        skip_quoted(chars, start)?
    } else {
        start
    };
    if c == '-' || c == '+' {
        i += 1;
    }
    loop {
        match chars.get(i) {
            Some(c) if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '@' | '?') => i += 1,
            Some('`') if i > start && chars[i - 1] == '.' => i = skip_quoted(chars, i)?,
            _ => break,
        }
    }
    if i == start {
        return None;
    }
    if chars.get(i) == Some(&'(') {
        let mut depth = 1;
        i += 1;
        while i < chars.len() {
            if matches!(chars[i], '\'' | '"' | '`') {
                i = skip_quoted(chars, i)?;
                continue;
            }
            if chars[i] == '(' {
                depth += 1;
            }
            if chars[i] == ')' {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            i += 1;
        }
        return None;
    }
    Some(i)
}

fn keyword(word: &str) -> bool {
    [
        "CASE",
        "DATE",
        "DATETIME",
        "TIME",
        "TIMESTAMP",
        "TIMESTAMPTZ",
        "INTERVAL",
    ]
    .iter()
    .any(|keyword| word.eq_ignore_ascii_case(keyword))
}

fn case_end(chars: &[char], start: usize) -> Option<usize> {
    if !chars
        .get(start)
        .is_some_and(|c| c.eq_ignore_ascii_case(&'c'))
    {
        return None;
    }
    let mut i = start;
    let mut depth = 0usize;
    while i < chars.len() {
        if let Some(end) = skip_comment(chars, i).ok()? {
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(chars, i)?;
        } else if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let begin = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[begin..i].iter().collect();
            if word.eq_ignore_ascii_case("CASE") {
                depth += 1;
            } else if word.eq_ignore_ascii_case("END") {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            } else if begin == start {
                return None;
            }
        } else if i == start {
            return None;
        } else {
            i += 1;
        }
    }
    None
}

fn preceding_case_start(sql: &str) -> Option<usize> {
    let chars: Vec<char> = sql.chars().collect();
    let mut stack = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = skip_comment(&chars, i).ok()? {
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i)?;
        } else if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if word.eq_ignore_ascii_case("CASE") {
                stack.push(start);
            } else if word.eq_ignore_ascii_case("END") {
                let start = stack.pop()?;
                if i == chars.len() {
                    return Some(chars[..start].iter().map(|c| c.len_utf8()).sum());
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn is_type_constructor(prefix: &str) -> bool {
    let word = prefix
        .trim_end()
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    ["STRUCT", "ARRAY", "RANGE"]
        .iter()
        .any(|name| word.eq_ignore_ascii_case(name))
}

fn type_end(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = start;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(chars, i)?;
            continue;
        }
        if chars[i] == '<' {
            depth += 1;
        }
        if chars[i] == '>' {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

fn top_level_keyword_end(sql: &str, keyword: &str) -> Result<Option<usize>, &'static str> {
    crate::cancellation::check()?;
    let chars: Vec<char> = sql.chars().collect();
    let mut depth = 0usize;
    let mut i = 0;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if let Some(end) = skip_comment(&chars, i)? {
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).unwrap_or(chars.len());
        } else if chars[i] == '(' {
            depth += 1;
            i += 1;
        } else if chars[i] == ')' {
            depth = depth.saturating_sub(1);
            i += 1;
        } else if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            if depth == 0
                && chars[start..i]
                    .iter()
                    .collect::<String>()
                    .eq_ignore_ascii_case(keyword)
            {
                return Ok(Some(chars[..i].iter().map(|c| c.len_utf8()).sum()));
            }
        } else {
            i += 1;
        }
    }
    Ok(None)
}

fn known_integer_function(value: &str) -> bool {
    if value
        .as_bytes()
        .get(..14)
        .is_some_and(|s| s.eq_ignore_ascii_case(b"CAST(GROUPING("))
        && value
            .as_bytes()
            .get(value.len().saturating_sub(11)..)
            .is_some_and(|s| s.eq_ignore_ascii_case(b" AS BIGINT)"))
    {
        return true;
    }
    value.split_once('(').is_some_and(|(name, _)| {
        [
            "COUNT",
            "COUNT_IF",
            "COUNTIF",
            "ROW_NUMBER",
            "RANK",
            "DENSE_RANK",
        ]
        .iter()
        .any(|v| name.eq_ignore_ascii_case(v))
    })
}

fn numeric_literal(value: &str) -> bool {
    if value.parse::<f64>().is_ok() {
        return true;
    }
    let value = value.trim();
    let upper = value.to_ascii_uppercase();
    if let Some(inner) = upper
        .strip_prefix("CAST(")
        .and_then(|s| s.strip_suffix(')'))
        && let Some((number, typ)) = inner.rsplit_once(" AS ")
    {
        return matches!(typ.trim(), "BIGINT" | "DOUBLE") && number.trim().parse::<f64>().is_ok();
    }
    false
}

fn aggregate_operand(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    [
        "BIG_SUM",
        "BIG_SUM_DISTINCT",
        "BIG_AVG",
        "BIG_AVG_DISTINCT",
        "BIG_MIN",
        "BIG_MAX",
        "BIG_MIN_DISTINCT",
        "BIG_MAX_DISTINCT",
    ]
    .iter()
    .any(|name| upper.starts_with(&format!("BQ_INTERNAL.`{name}`(")))
}

fn rewrite_membership(sql: String) -> Result<String, &'static str> {
    crate::cancellation::check()?;
    if !sql.contains("struct_pack(")
        && !sql.contains("big_cast")
        && !sql.to_ascii_uppercase().contains("COLLATE(")
        && !sql
            .as_bytes()
            .windows(2)
            .any(|word| word.eq_ignore_ascii_case(b"IN"))
    {
        return Ok(sql);
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut next_cancel_check = 0;
    let mut struct_prefix = None;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).unwrap_or(chars.len());
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if chars[i].is_ascii_alphabetic()
            && (i == 0 || !chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_')
        {
            let mut end = i + 1;
            while chars
                .get(end)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                end += 1;
            }
            let word: String = chars[i..end].iter().collect();
            let before = out.trim_end();
            let negated = (word.eq_ignore_ascii_case("IN") || word.eq_ignore_ascii_case("BETWEEN"))
                && before
                    .get(before.len().saturating_sub(3)..)
                    .is_some_and(|s| s.eq_ignore_ascii_case("NOT"))
                && before[..before.len() - 3]
                    .chars()
                    .last()
                    .is_some_and(char::is_whitespace);
            let before_operand = if negated {
                before[..before.len() - 3].trim_end()
            } else {
                before
            };
            if (word.eq_ignore_ascii_case("IN") || word.eq_ignore_ascii_case("BETWEEN"))
                && let Some(start) = simple_operand_start(before_operand)
            {
                let mut start = start;
                if before_operand[start..].eq_ignore_ascii_case("END")
                    && let Some(case_start) = preceding_case_start(before_operand)
                {
                    start = case_start;
                }
                if start > 0 && matches!(before_operand.as_bytes()[start - 1], b'-' | b'+') {
                    let prefix = before_operand[..start - 1].trim_end();
                    let unary = prefix.is_empty()
                        || prefix
                            .chars()
                            .last()
                            .is_some_and(|c| "(,=<>+-*/".contains(c))
                        || prefix
                            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                            .next_back()
                            .is_some_and(|word| {
                                ["SELECT", "WHEN", "THEN", "ELSE", "AND", "OR", "NOT", "BY"]
                                    .iter()
                                    .any(|keyword| word.eq_ignore_ascii_case(keyword))
                            });
                    if unary {
                        start -= 1;
                    }
                }
                while start > 0 && out.as_bytes()[start - 1] == b'.' {
                    let Some(previous) = simple_operand_start(&out[..start - 1]) else {
                        break;
                    };
                    start = previous;
                }
                loop {
                    let prefix = before_operand[..start].trim_end();
                    let Some(operator) = prefix.chars().last() else {
                        break;
                    };
                    if !"+-*/%".contains(operator) {
                        break;
                    }
                    let preceding = prefix[..prefix.len() - operator.len_utf8()].trim_end();
                    let Some(previous) = simple_operand_start(preceding) else {
                        break;
                    };
                    let operand = preceding[previous..].trim();
                    if [
                        "SELECT", "WHERE", "WHEN", "THEN", "ELSE", "AND", "OR", "NOT", "BY",
                    ]
                    .iter()
                    .any(|word| operand.eq_ignore_ascii_case(word))
                    {
                        break;
                    }
                    start = previous;
                }
                let left = before_operand[start..].trim().to_string();
                let prefix = before_operand[..start].trim_end();
                if word.eq_ignore_ascii_case("IN")
                    && prefix
                        .split_whitespace()
                        .last()
                        .is_some_and(|w| w.eq_ignore_ascii_case("FOR"))
                {
                    out.extend(chars[i..end].iter());
                    i = end;
                    continue;
                }
                let mut next = end;
                while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                    next += 1;
                }
                let mut operands = Vec::new();
                let mut finish = next;
                if word.eq_ignore_ascii_case("IN") && chars.get(next) == Some(&'(') {
                    if let Ok((args, end)) = crate::function_args(&chars, next)
                        && !args.is_empty()
                    {
                        operands = args;
                        finish = end;
                    }
                } else if word.eq_ignore_ascii_case("BETWEEN")
                    && let Some(first) = operand_end(&chars, next)
                {
                    let mut and = first;
                    while chars.get(and).is_some_and(|c| c.is_whitespace()) {
                        and += 1;
                    }
                    if chars
                        .get(and..and + 3)
                        .is_some_and(|s| s.iter().collect::<String>().eq_ignore_ascii_case("AND"))
                    {
                        let mut last = and + 3;
                        while chars.get(last).is_some_and(|c| c.is_whitespace()) {
                            last += 1;
                        }
                        if let Some(end) = operand_end(&chars, last) {
                            operands.push(chars[next..first].iter().collect());
                            operands.push(chars[last..end].iter().collect());
                            finish = end;
                        }
                    }
                }
                let structured = |s: &str| {
                    s.to_ascii_lowercase().contains("struct_pack(")
                        || s.to_ascii_lowercase().contains("big_cast")
                        || crate::functions::unwrap_collation(s).is_some()
                };
                let integer_literal = |s: &str| {
                    let s = s.trim();
                    let s = s
                        .strip_prefix('-')
                        .or_else(|| s.strip_prefix('+'))
                        .unwrap_or(s);
                    let s = s
                        .strip_prefix("CAST(")
                        .and_then(|s| s.strip_suffix(" AS BIGINT)"))
                        .unwrap_or(s);
                    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
                };
                if word.eq_ignore_ascii_case("IN")
                    && !operands.is_empty()
                    && !structured(&left)
                    && operands.iter().all(|item| {
                        integer_literal(item) || item.trim().eq_ignore_ascii_case("NULL")
                    })
                {
                    out.extend(chars[i..end].iter());
                    i = end;
                    continue;
                }
                if !left.eq_ignore_ascii_case("NOT")
                    && word.eq_ignore_ascii_case("IN")
                    && operands.first().is_some_and(|value| {
                        let value = value.trim_start();
                        value
                            .get(..6)
                            .is_some_and(|word| word.eq_ignore_ascii_case("SELECT"))
                            || value
                                .get(..4)
                                .is_some_and(|word| word.eq_ignore_ascii_case("WITH"))
                    })
                {
                    if operands.len() != 1 {
                        return Err("IN subquery must return one column");
                    }
                    let query = &operands[0];
                    if let Some((value, query, spec)) =
                        crate::quantified::collated_like_source(&left, query, false)?
                    {
                        out.truncate(start);
                        out.push_str(&format!(
                            "bq_collation_key({value}, {spec}) {}IN (SELECT bq_collation_key(COLUMNS(*), {spec}) FROM ({query}) AS __bq_in)",
                            if negated { "NOT " } else { "" }
                        ));
                        i = finish;
                        continue;
                    }
                    if let Some(expression) =
                        struct_unnest_membership(&left, query, negated, "__bq_struct_in_")
                    {
                        if struct_prefix.is_none() {
                            let words = crate::recursive_sets::tokens(&chars)?;
                            let mut prefix = "__bq_struct_in_".to_string();
                            while {
                                let upper = prefix.to_ascii_uppercase();
                                words.iter().any(|w| w.word.starts_with(&upper))
                            } {
                                if prefix.len() > 64 {
                                    return Err("struct membership internal name limit exceeded");
                                }
                                prefix.push('_');
                            }
                            struct_prefix = Some(prefix);
                        }
                        let prefix = struct_prefix.as_deref().unwrap();
                        let expression = if prefix == "__bq_struct_in_" {
                            expression
                        } else {
                            struct_unnest_membership(&left, query, negated, prefix)
                                .ok_or("invalid struct membership")?
                        };
                        out.truncate(start);
                        out.push_str(&expression);
                        i = finish;
                        continue;
                    }
                    out.truncate(start);
                    out.push_str(&format!("list_extract(list_transform([{left}], lambda v: CASE WHEN v IS NULL THEN NULL ELSE struct_pack(nan := (typeof(v) IN ('DOUBLE', 'FLOAT') AND coalesce(isnan(TRY_CAST(v AS DOUBLE)), FALSE)), value := v) END), 1) {}IN (SELECT CASE WHEN COLUMNS(*) IS NULL THEN NULL ELSE struct_pack(nan := FALSE, value := COLUMNS(*)) END FROM ({query}) AS __bq_in)", if negated { "NOT " } else { "" }));
                    i = finish;
                    continue;
                }
                if !left.eq_ignore_ascii_case("NOT")
                    && word.eq_ignore_ascii_case("IN")
                    && !operands.is_empty()
                    && !operands[0]
                        .trim_start()
                        .get(..6)
                        .is_some_and(|word| word.eq_ignore_ascii_case("SELECT"))
                    && !(structured(&left) || operands.iter().any(|value| structured(value)))
                {
                    let mut expression = String::new();
                    for (index, operand) in operands.iter().enumerate() {
                        expression.push_str(&format!(
                            "list_extract(list_transform([bq_internal.`eq`(__bq_value, {operand})], lambda __bq_match_{index}: CASE WHEN __bq_match_{index} IS TRUE THEN TRUE ELSE "
                        ));
                    }
                    expression.push_str(&format!(
                        "CASE WHEN {} THEN NULL ELSE FALSE END",
                        (0..operands.len())
                            .map(|index| format!("__bq_match_{index} IS NULL"))
                            .collect::<Vec<_>>()
                            .join(" OR ")
                    ));
                    for _ in 0..operands.len() {
                        expression.push_str(" END), 1)");
                    }
                    out.truncate(start);
                    out.push_str(&format!("{}list_extract(list_transform([{left}], lambda __bq_value: CASE WHEN __bq_value IS NULL THEN NULL ELSE {expression} END), 1)", if negated { "NOT " } else { "" }));
                    i = finish;
                    continue;
                }
                if !left.eq_ignore_ascii_case("NOT")
                    && !operands.is_empty()
                    && (structured(&left) || operands.iter().any(|s| structured(s)))
                {
                    let mut collation: Option<String> = None;
                    let mut has_collation = false;
                    for value in core::iter::once(&left).chain(operands.iter()) {
                        if let Some((_, spec)) = crate::functions::unwrap_collation(value) {
                            has_collation = true;
                            let normalized = spec.trim().trim_matches(['\'', '"']);
                            if normalized.is_empty() {
                                continue;
                            }
                            if collation.as_ref().is_some_and(|other| {
                                !other
                                    .trim()
                                    .trim_matches(['\'', '"'])
                                    .eq_ignore_ascii_case(normalized)
                            }) {
                                return Err("Conflicting collations");
                            }
                            collation = Some(spec);
                        }
                    }
                    let key = |value: &str| {
                        if has_collation {
                            let raw = crate::functions::unwrap_collation(value)
                                .map_or_else(|| value.to_string(), |(v, _)| v);
                            format!(
                                "bq_collation_key({raw}, {})",
                                collation.as_deref().unwrap_or("''")
                            )
                        } else {
                            value.to_string()
                        }
                    };
                    let mut values = alloc::vec![format!("{} AS bq_v", key(&left))];
                    values.extend(
                        operands
                            .iter()
                            .enumerate()
                            .map(|(i, v)| format!("{} AS bq_{i}", key(v))),
                    );
                    let predicate = if word.eq_ignore_ascii_case("IN") {
                        let mut terms = (0..operands.len())
                            .map(|i| format!("bq_internal.`eq`(bq_v,bq_{i})"))
                            .collect::<Vec<_>>();
                        while terms.len() > 32 {
                            terms = terms
                                .chunks(32)
                                .map(|chunk| format!("({})", chunk.join(" OR ")))
                                .collect();
                        }
                        terms.join(" OR ")
                    } else {
                        "bq_internal.`ge`(bq_v,bq_0) AND bq_internal.`le`(bq_v,bq_1)".to_string()
                    };
                    out.truncate(start);
                    out.push_str(&format!(
                        "{}(SELECT {predicate} FROM (SELECT {}))",
                        if negated { "NOT " } else { "" },
                        values.join(", ")
                    ));
                    i = finish;
                    continue;
                }
                if !left.eq_ignore_ascii_case("NOT")
                    && word.eq_ignore_ascii_case("BETWEEN")
                    && operands.len() == 2
                    && !operands
                        .iter()
                        .all(|operand| operand.trim().eq_ignore_ascii_case("NULL"))
                    && !operands
                        .iter()
                        .any(|operand| operand.trim_start().starts_with('\''))
                    && !prefix.split_whitespace().last().is_some_and(|word| {
                        ["DATE", "DATETIME", "TIME", "TIMESTAMP"]
                            .iter()
                            .any(|kind| word.eq_ignore_ascii_case(kind))
                    })
                    && ![
                        " AS DATE)",
                        " AS DATETIME)",
                        " AS TIME)",
                        " AS TIMESTAMP)",
                        " AS TIMESTAMPTZ)",
                    ]
                    .iter()
                    .any(|suffix| {
                        left.get(left.len().saturating_sub(suffix.len())..)
                            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
                    })
                {
                    out.truncate(start);
                    out.push_str(&format!(
                        "{}list_extract(list_transform([struct_pack(v := {left}, lo := {}, hi := {})], lambda __bq_between: bq_internal.`ge`(__bq_between.v, __bq_between.lo) AND bq_internal.`le`(__bq_between.v, __bq_between.hi)), 1)",
                        if negated { "NOT " } else { "" }, operands[0], operands[1]
                    ));
                    i = finish;
                    continue;
                }
            }
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    Ok(out)
}

fn struct_unnest_membership(
    left: &str,
    query: &str,
    negated: bool,
    prefix: &str,
) -> Option<String> {
    let value = left.trim();
    let chars: Vec<char> = value.chars().collect();
    if chars.contains(&'[') {
        return None;
    }
    let tuple = chars.first() == Some(&'(')
        && crate::function_args(&chars, 0)
            .ok()
            .is_some_and(|(items, end)| items.len() > 1 && end == chars.len());
    let upper = value.to_ascii_uppercase();
    if !tuple && !upper.starts_with("STRUCT_PACK(") && !upper.contains(" AS STRUCT(") {
        return None;
    }
    let query = query.trim();
    let body = query
        .get(..6)?
        .eq_ignore_ascii_case("SELECT")
        .then(|| query[6..].trim())?;
    let open = body
        .get(..6)?
        .eq_ignore_ascii_case("UNNEST")
        .then(|| body[6..].trim_start())?;
    let chars: Vec<char> = open.chars().collect();
    if chars.first() != Some(&'(') {
        return None;
    }
    let (args, end) = crate::function_args(&chars, 0).ok()?;
    if args.len() != 1 || chars[end..].iter().any(|c| !c.is_whitespace()) {
        return None;
    }
    let array = &args[0];
    let result = format!(
        "list_extract(list_transform([{left}], lambda {prefix}l: list_extract(list_transform([list_transform({array}, lambda {prefix}r: bq_struct_eq({prefix}l, {prefix}r))], lambda {prefix}m: CASE WHEN list_contains({prefix}m, TRUE) THEN TRUE WHEN len(list_filter({prefix}m, lambda {prefix}v: {prefix}v IS NULL)) > 0 THEN NULL ELSE FALSE END), 1)), 1)"
    );
    Some(if negated {
        format!("NOT ({result})")
    } else {
        result
    })
}

fn window_aliases(sql: &str) -> Result<Option<(usize, Vec<String>)>, &'static str> {
    crate::cancellation::check()?;
    let Some(qualify) = top_level_keyword_end(sql, "QUALIFY")? else {
        return Ok(None);
    };
    let select = top_level_keyword_end(sql, "SELECT")?.unwrap_or(0);
    let end = top_level_keyword_end(sql, "FROM")?
        .map(|v| v - 4)
        .unwrap_or(qualify - 7);
    if end < select {
        return Ok(None);
    }
    let wrapped = format!("({})", &sql[select..end]);
    let chars: Vec<char> = wrapped.chars().collect();
    let (items, _) = crate::function_args(&chars, 0)?;
    let mut aliases = Vec::new();
    for item in items {
        let item = item.trim();
        let Some(split) = item.rfind(char::is_whitespace) else {
            continue;
        };
        let name = item[split..].trim();
        let expr = item[..split].trim_end();
        let expr = if expr
            .get(expr.len().saturating_sub(3)..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(" AS"))
        {
            expr[..expr.len() - 3].trim_end()
        } else {
            expr
        };
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && expr.to_ascii_uppercase().contains("OVER")
        {
            aliases.push(name.to_string());
        }
    }
    Ok(Some((sql[..qualify].chars().count(), aliases)))
}

fn aggregate_aliases(sql: &str) -> Result<Option<(usize, Vec<String>)>, &'static str> {
    crate::cancellation::check()?;
    let Some(having) = top_level_keyword_end(sql, "HAVING")? else {
        return Ok(None);
    };
    let Some(select) = top_level_keyword_end(sql, "SELECT")? else {
        return Ok(None);
    };
    let Some(from) = top_level_keyword_end(sql, "FROM")? else {
        return Ok(None);
    };
    if from - 4 < select {
        return Ok(None);
    }
    let wrapped = format!("({})", &sql[select..from - 4]);
    let chars: Vec<char> = wrapped.chars().collect();
    let (items, _) = crate::function_args(&chars, 0)?;
    let mut aliases = Vec::new();
    for item in items {
        let item = item.trim();
        let Some(split) = item.rfind(char::is_whitespace) else {
            continue;
        };
        let name = item[split..].trim();
        let expr = item[..split].trim_end();
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && [
                "COUNT(", "SUM(", "AVG(", "MIN(", "MAX(", "BIG_SUM", "BIG_AVG", "BIG_MIN",
                "BIG_MAX",
            ]
            .iter()
            .any(|function| expr.to_ascii_uppercase().contains(function))
        {
            aliases.push(name.to_string());
        }
    }
    Ok(Some((sql[..having].chars().count(), aliases)))
}
