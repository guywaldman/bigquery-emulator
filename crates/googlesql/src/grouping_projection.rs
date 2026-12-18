use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn identifier(value: &str) -> bool {
    let mut chars = value.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn keys(
    value: &str,
    out: &mut Vec<String>,
    ordinal: &mut bool,
    depth: usize,
) -> Result<(), &'static str> {
    if depth > 50 {
        return Err("grouping set nesting limit exceeded");
    }
    let value = value.trim();
    if value.parse::<u64>().is_ok() {
        *ordinal = true;
        return Ok(());
    }
    if identifier(value) {
        out.push(value.to_string());
        return Ok(());
    }
    let mut rest = value;
    for word in ["ROLLUP", "CUBE"] {
        if value
            .get(..word.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(word))
        {
            rest = value[word.len()..].trim_start();
            break;
        }
    }
    if !rest.starts_with('(') {
        return Ok(());
    }
    let chars: Vec<char> = rest.chars().collect();
    let (items, end) = super::function_args(&chars, 0)?;
    if chars[end..].iter().any(|c| !c.is_whitespace()) {
        return Ok(());
    }
    for item in items {
        keys(&item, out, ordinal, depth + 1)?;
    }
    Ok(())
}

fn expression(value: &str, keys: &[String], binding: &str) -> Option<String> {
    let value = value.trim();
    let (base, body) = if let Some(open) = value.find('(') {
        let name = value[..open].trim();
        if !["UPPER", "LOWER", "ABS"]
            .iter()
            .any(|f| name.eq_ignore_ascii_case(f))
            || !value.ends_with(')')
        {
            return None;
        }
        let base = value[open + 1..value.len() - 1].trim();
        if !identifier(base) {
            return None;
        }
        (base, format!("{name}({binding})"))
    } else {
        let end = value.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')?;
        let base = &value[..end];
        if !identifier(base) {
            return None;
        }
        let rest = value[end..].trim_start();
        let op = rest.chars().next()?;
        if !matches!(op, '+' | '-' | '*' | '/') {
            return None;
        }
        let rhs = rest[1..].trim();
        if rhs.is_empty() || rhs.parse::<f64>().is_err() {
            return None;
        }
        (base, format!("{binding} {op} {rhs}"))
    };
    if !keys.iter().any(|key| key.eq_ignore_ascii_case(base)) {
        return None;
    }
    Some(format!(
        "list_extract(list_transform([{base}], lambda {binding}: {body}), 1)"
    ))
}

fn projections(
    value: &str,
    keys: &[String],
    binding: &str,
    ordering: bool,
) -> Result<Option<String>, &'static str> {
    let chars: Vec<char> = format!("({value})").chars().collect();
    let (items, _) = super::function_args(&chars, 0)?;
    let mut result = Vec::with_capacity(items.len());
    let mut changed = false;
    for item in items {
        let (expr, suffix) = if ordering {
            let trimmed = item.trim();
            let mut end = trimmed.len();
            for word in [" NULLS FIRST", " NULLS LAST"] {
                if trimmed[..end].to_ascii_uppercase().ends_with(word) {
                    end -= word.len();
                    break;
                }
            }
            for word in [" ASC", " DESC"] {
                if trimmed[..end].to_ascii_uppercase().ends_with(word) {
                    end -= word.len();
                    break;
                }
            }
            (&trimmed[..end], &trimmed[end..])
        } else if let Some((expr, _)) = super::clause(&item, "AS") {
            (expr, &item[expr.len()..])
        } else {
            (item.as_str(), "")
        };
        if let Some(rewritten) = expression(expr, keys, binding) {
            changed = true;
            result.push(format!("{rewritten}{suffix}"));
        } else {
            result.push(item);
        }
    }
    Ok(changed.then(|| result.join(", ")))
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    let bytes = sql.as_bytes();
    if !bytes.iter().enumerate().any(|(i, _)| {
        [b"GROUPING".as_slice(), b"ROLLUP", b"CUBE"]
            .iter()
            .any(|word| {
                bytes
                    .get(i..i + word.len())
                    .is_some_and(|part| part.eq_ignore_ascii_case(word))
            })
    }) {
        return Ok(Cow::Borrowed(sql));
    }
    if sql.contains("--") || sql.contains("/*") {
        return Ok(Cow::Borrowed(sql));
    }
    let Some((prefix, select)) = super::clause(sql, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((projection, from)) = super::clause(select, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((source, group)) = super::clause(from, "GROUP BY") else {
        return Ok(Cow::Borrowed(sql));
    };
    let group_start = group.trim_start();
    let name = if group_start
        .get(..13)
        .is_some_and(|s| s.eq_ignore_ascii_case("GROUPING SETS"))
    {
        13
    } else if group_start
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("ROLLUP"))
    {
        6
    } else if group_start
        .get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("CUBE"))
    {
        4
    } else {
        return Ok(Cow::Borrowed(sql));
    };
    let rest = group_start[name..].trim_start();
    if !rest.starts_with('(') {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = rest.chars().collect();
    let (items, _) = super::function_args(&chars, 0)?;
    let mut grouped = Vec::new();
    let mut ordinal = false;
    for item in items {
        keys(&item, &mut grouped, &mut ordinal, 0)?;
    }
    if grouped.is_empty() || ordinal {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = format!("({projection})").chars().collect();
    let (items, _) = super::function_args(&chars, 0)?;
    for item in items {
        if let Some((expr, alias)) = super::clause(&item, "AS")
            && identifier(alias)
            && grouped.iter().any(|key| key.eq_ignore_ascii_case(alias))
            && !expr.eq_ignore_ascii_case(alias)
        {
            return Ok(Cow::Borrowed(sql));
        }
    }
    let mut binding = "__bq_group_value".to_string();
    while sql
        .as_bytes()
        .windows(binding.len())
        .any(|s| s.eq_ignore_ascii_case(binding.as_bytes()))
    {
        if binding.len() > 64 {
            return Err("grouping internal name limit exceeded");
        }
        binding.push('_');
    }
    let Some(new_projection) = projections(projection, &grouped, &binding, false)? else {
        return Ok(Cow::Borrowed(sql));
    };
    let mut new_group = None;
    if let Some((group_prefix, order)) = super::clause(group, "ORDER BY") {
        let (order, limit) = super::clause(order, "LIMIT")
            .map_or((order, None), |(order, limit)| (order, Some(limit)));
        let semicolon = order.trim_end().ends_with(';');
        let order_expr = if semicolon {
            order.trim_end().trim_end_matches(';')
        } else {
            order
        };
        if let Some(rewritten) = projections(order_expr, &grouped, &binding, true)? {
            new_group = Some(format!(
                "{group_prefix} ORDER BY {rewritten}{}{}",
                if semicolon { ";" } else { "" },
                limit.map_or(String::new(), |v| format!(" LIMIT {v}"))
            ));
        }
    }
    Ok(Cow::Owned(format!(
        "{prefix} SELECT {new_projection} FROM {source} GROUP BY {}",
        new_group.as_deref().unwrap_or(group)
    )))
}
