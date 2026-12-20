use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(crate) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    rewrite_inner(sql, 0)
}

fn rewrite_inner(sql: &str, depth: usize) -> Result<Cow<'_, str>, &'static str> {
    if depth > 64 {
        return Err("aggregate filter nesting too deep");
    }
    if !sql
        .as_bytes()
        .windows(5)
        .any(|w| w.eq_ignore_ascii_case(b"WHERE"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut next_check = 0;
    while i < chars.len() {
        if i >= next_check {
            super::cancellation::check()?;
            next_check = i.saturating_add(1024);
        }
        if let Some(end) = super::skip_comment(&chars, i)? {
            out.extend(&chars[i..end]);
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            let end = super::skip_quoted(&chars, i).ok_or("unterminated quote")?;
            out.extend(&chars[i..end]);
            i = end;
        } else if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            let mut open = i;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            let aggregate = ["COUNT", "SUM", "AVG", "MIN", "MAX", "COUNTIF", "ARRAY_AGG"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n));
            if !aggregate || chars.get(open) != Some(&'(') {
                out.push_str(&name);
                continue;
            }
            let (args, end) = super::function_args(&chars, open)?;
            let filter = args
                .last()
                .and_then(|last| super::clause(last, "WHERE"))
                .map(|(value, predicate)| (value.to_string(), predicate.to_string()));
            if name.eq_ignore_ascii_case("ARRAY_AGG")
                && let Some((value, predicate)) = &filter
                && args.len() == 1
            {
                out.push_str(&array_agg(value, predicate, depth)?);
                i = end;
                continue;
            }
            if let Some((last_value, predicate)) = filter
                && args.len() == 1
                && !(last_value.trim() == "*" && !name.eq_ignore_ascii_case("COUNT"))
                && !last_value.trim().eq_ignore_ascii_case("DISTINCT *")
                && !predicate.is_empty()
                && ["ORDER BY", "LIMIT", "HAVING", "GROUP BY"]
                    .iter()
                    .all(|c| super::clause(&predicate, c).is_none())
            {
                let predicate = rewrite_inner(&predicate, depth + 1)?;
                let arg = rewrite_inner(&last_value, depth + 1)?;
                let mut value = arg.trim();
                let distinct = super::starts_distinct(value);
                if distinct {
                    value = value[8..].trim_start();
                }
                if value == "*" {
                    value = "1";
                }
                out.push_str(&format!(
                    "{name}({}CASE WHEN bq_internal.`countif_bool`({predicate}) THEN ({value}) END)",
                    if distinct { "DISTINCT " } else { "" }
                ));
                i = end;
            } else {
                out.push_str(&name);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(Cow::Owned(out))
}

fn array_agg(value: &str, predicate: &str, depth: usize) -> Result<String, &'static str> {
    let (predicate, limit) =
        super::clause(predicate, "LIMIT").map_or((predicate, None), |(p, n)| (p, Some(n)));
    let (predicate, order) =
        super::clause(predicate, "ORDER BY").map_or((predicate, None), |(p, o)| (p, Some(o)));
    if predicate.is_empty()
        || super::clause(predicate, "HAVING").is_some()
        || super::clause(predicate, "GROUP BY").is_some()
    {
        return Err("unsupported filtered ARRAY_AGG clause");
    }
    if let Some(n) = limit
        && (n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err("ARRAY_AGG LIMIT must be a non-negative integer");
    }
    let order = if let Some(order) = order {
        let wrapped: Vec<char> = format!("({order})").chars().collect();
        let (terms, _) = super::function_args(&wrapped, 0)?;
        for term in terms {
            let mut words = term.split_ascii_whitespace();
            let column = words.next().ok_or("invalid ARRAY_AGG ordering")?;
            if !column.split('.').all(|part| {
                !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            }) || words.any(|word| {
                !["ASC", "DESC", "NULLS", "FIRST", "LAST"]
                    .iter()
                    .any(|allowed| word.eq_ignore_ascii_case(allowed))
            }) {
                return Err("unsupported filtered ARRAY_AGG ordering");
            }
        }
        format!(" ORDER BY {order}")
    } else {
        String::new()
    };
    let (value, ignore) = if let Some((v, tail)) = super::clause(value, "IGNORE NULLS") {
        if !tail.is_empty() {
            return Err("invalid ARRAY_AGG clause");
        }
        (v, true)
    } else if let Some((v, tail)) = super::clause(value, "RESPECT NULLS") {
        if !tail.is_empty() {
            return Err("invalid ARRAY_AGG clause");
        }
        (v, false)
    } else {
        (value, false)
    };
    let distinct = super::starts_distinct(value);
    let value = if distinct {
        value[8..].trim_start()
    } else {
        value.trim()
    };
    if value.is_empty()
        || (distinct && !order.is_empty())
        || value.contains("__bq_filtered_")
        || predicate.contains("__bq_filtered_")
    {
        return Err("unsupported filtered ARRAY_AGG expression");
    }
    let value = rewrite_inner(value, depth + 1)?;
    let predicate = rewrite_inner(predicate, depth + 1)?;
    let rows = format!(
        "list({}CASE WHEN bq_internal.`countif_bool`({predicate}) THEN struct_pack(v := {value}) END{order})",
        if distinct { "DISTINCT " } else { "" }
    );
    let keep = if ignore {
        " AND __bq_filtered_item.v IS NOT NULL"
    } else {
        ""
    };
    let filtered = format!(
        "list_filter(__bq_filtered_rows, lambda __bq_filtered_item: __bq_filtered_item IS NOT NULL{keep})"
    );
    let filtered = limit.map_or(filtered.clone(), |n| {
        format!("list_slice({filtered}, 1, {n})")
    });
    Ok(format!(
        "list_extract(list_transform([{rows}], lambda __bq_filtered_rows: CASE WHEN len({filtered}) = 0 THEN NULL ELSE list_transform({filtered}, lambda __bq_filtered_item: __bq_filtered_item.v) END), 1)"
    ))
}
