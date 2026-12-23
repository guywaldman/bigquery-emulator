use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

fn has_aggregate(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    [
        "BIG_SUM",
        "BIG_AVG",
        "BIG_MIN",
        "BIG_MAX",
        "STDDEV",
        "VARIANCE",
        "VAR_POP(",
        "VAR_SAMP(",
        "WINDOW_NUMERIC",
        " OVER(",
        " OVER (",
        "CORR(",
        "COVAR_POP(",
        "COVAR_SAMP(",
        "COUNT(",
        "ANY_VALUE(",
        "MAX_BY(",
        "MIN_BY(",
        "APPROX_COUNT_DISTINCT",
        "APPROX_QUANTILES",
        "GROUPING(",
    ]
    .iter()
    .any(|name| upper.contains(name))
        || crate::stat_aggregation::has_checked_binary(&upper)
        || (upper.contains("LIST") && contains_list_aggregate(value))
}

fn contains_list_aggregate(value: &str) -> bool {
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if let Ok(Some(end)) = super::skip_comment(&chars, i) {
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            let Some(end) = super::skip_quoted(&chars, i) else {
                return false;
            };
            i = end;
        } else if (i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_'))
            && chars.get(i..i + 4).is_some_and(|w| {
                w[0].eq_ignore_ascii_case(&'l')
                    && w[1].eq_ignore_ascii_case(&'i')
                    && w[2].eq_ignore_ascii_case(&'s')
                    && w[3].eq_ignore_ascii_case(&'t')
            })
            && chars
                .get(i + 4)
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == '_'))
        {
            i += 4;
            while chars.get(i).is_some_and(|c| c.is_whitespace()) {
                i += 1;
            }
            if chars.get(i) == Some(&'(') {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

pub(super) fn aggregate_expression(expr: &str) -> Option<String> {
    if expr.len() > 65536 {
        return None;
    }
    let (expr, mut alias) =
        super::clause(expr, "AS").map_or((expr, None), |(a, b)| (a, Some(String::from(b))));
    let chars: Vec<char> = expr.chars().collect();
    let mut values = Vec::new();
    let mut operators = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        let start = i;
        if chars.get(i) == Some(&'(') {
            i = super::function_args(&chars, i).ok()?.1;
        } else {
            while let Some(c) = chars.get(i) {
                if *c == '"' || *c == '`' {
                    i = super::skip_quoted(&chars, i)?;
                } else if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '?') {
                    i += 1;
                } else {
                    break;
                }
            }
        }
        if i == start {
            return None;
        }
        if chars.get(i) == Some(&'(') {
            i = super::function_args(&chars, i).ok()?.1;
        }
        while chars.get(i) == Some(&'.') {
            i += 1;
            if matches!(chars.get(i), Some('"' | '`')) {
                i = super::skip_quoted(&chars, i)?;
            } else {
                let start = i;
                while chars
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
                {
                    i += 1;
                }
                if i == start {
                    return None;
                }
            }
        }
        let after_function = i;
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        if chars
            .get(i..i + 4)
            .is_some_and(|word| word.iter().collect::<String>().eq_ignore_ascii_case("OVER"))
        {
            let mut open = i + 4;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if chars.get(open) == Some(&'(') {
                i = super::function_args(&chars, open).ok()?.1;
            } else {
                i = after_function;
            }
        } else {
            i = after_function;
        }
        values.push(chars[start..i].iter().collect::<String>());
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        if i == chars.len() {
            break;
        }
        if !matches!(chars[i], '+' | '-' | '*' | '/') {
            let name: String = chars[i..].iter().collect();
            let name = name.trim();
            if alias.is_none()
                && i > after_function
                && !operators.is_empty()
                && !name.is_empty()
                && name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                alias = Some(String::from(name));
                break;
            }
            return None;
        }
        operators.push(chars[i]);
        i += 1;
    }
    if operators.is_empty()
        || values.len() != operators.len() + 1
        || !values.iter().any(|v| has_aggregate(v))
    {
        return None;
    }
    if values.len() == 2 {
        for quantile_index in 0..2 {
            let value = &values[quantile_index];
            for prefix in [
                "bq_internal.`array_offset`",
                "bq_internal.`array_ordinal`",
                "bq_internal.`array_safe_offset`",
                "bq_internal.`array_safe_ordinal`",
            ] {
                if !value
                    .strip_prefix(prefix)
                    .is_some_and(|suffix| suffix.starts_with('('))
                {
                    continue;
                }
                let chars: Vec<_> = value.chars().collect();
                let (args, _) = super::function_args(&chars, prefix.len()).ok()?;
                let [array, index] = args.as_slice() else {
                    continue;
                };
                let qprefix = "bq_internal.`approx_quantiles`";
                if !array.starts_with(&format!("{qprefix}(")) {
                    continue;
                }
                let chars: Vec<_> = array.chars().collect();
                let (args, _) = super::function_args(&chars, qprefix.len()).ok()?;
                let [aggregate, n] = args.as_slice() else {
                    continue;
                };
                let other = &values[1 - quantile_index];
                let q =
                    format!("{prefix}(bq_internal.`approx_quantiles`(bq_values.v0, {n}), {index})");
                let (left, right) = if quantile_index == 0 {
                    (q.as_str(), "bq_values.v1")
                } else {
                    ("bq_values.v1", q.as_str())
                };
                let result = format!(
                    "list_transform([struct_pack(v0 := {aggregate}, v1 := {other})], lambda bq_values: {left} {} {right})[1]",
                    operators[0]
                );
                return Some(if let Some(alias) = alias {
                    format!("{result} AS {alias}")
                } else {
                    result
                });
            }
        }
    }
    let fields = values
        .iter()
        .enumerate()
        .map(|(i, v)| format!("v{i} := {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let approximate = values
        .iter()
        .any(|v| v.to_ascii_uppercase().starts_with("APPROX_COUNT_DISTINCT("));
    let grouping = values
        .iter()
        .any(|v| v.to_ascii_uppercase().contains("GROUPING("));
    if approximate
        && values.iter().any(|v| {
            let v = v.to_ascii_uppercase();
            !v.starts_with("APPROX_COUNT_DISTINCT(")
                && !(v.starts_with("CAST(")
                    && (v.ends_with(" AS BIGINT)") || v.ends_with(" AS DOUBLE)")))
        })
    {
        return None;
    }
    let float = values.iter().any(|v| {
        let v = v.to_ascii_uppercase();
        v.starts_with("STDDEV_SAMP(")
            || v.contains("STDDEV_SAMP_CHECKED")
            || v.contains("STDDEV_POP_CHECKED")
            || v.contains("VARIANCE_POP")
            || v.contains("VARIANCE_SAMP_CHECKED")
            || v.starts_with("CORR(")
            || v.contains("COVAR_POP(")
            || v.contains("COVAR_SAMP(")
            || crate::stat_aggregation::has_checked_binary(&v)
            || v.ends_with(" AS DOUBLE)")
    }) || (approximate && operators.contains(&'/'));
    let integer_grouping = grouping
        && values.iter().all(|value| {
            let value = value.to_ascii_uppercase();
            value.contains("GROUPING(") || value.ends_with(" AS BIGINT)")
        });
    let integer = (approximate || integer_grouping) && !float;
    if integer_grouping && operators.len() == 1 && operators[0] != '/' {
        let mut result = format!("main.\"{}\"({}, {})", operators[0], values[0], values[1]);
        if let Some(alias) = alias {
            result.push_str(&format!(" AS {alias}"));
        }
        return Some(result);
    }
    let operand = |i| {
        if float {
            format!("CAST(bq_values.v{i} AS DOUBLE)")
        } else if integer {
            format!("CAST(bq_values.v{i} AS BIGINT)")
        } else {
            format!("bq_values.v{i}")
        }
    };
    let mut body = operand(0);
    for (i, op) in operators.iter().enumerate() {
        body.push_str(&format!(" {op} {}", operand(i + 1)));
    }
    let mut result =
        format!("list_transform([struct_pack({fields})], lambda bq_values: {body})[1]");
    if float {
        result = format!("CAST({result} AS DOUBLE)");
    } else if integer {
        result = format!("CAST({result} AS BIGINT)");
    }
    if let Some(alias) = alias {
        result.push_str(&format!(" AS {alias}"));
    }
    Some(result)
}

fn without_comments(value: &str) -> Option<String> {
    let chars: Vec<_> = value.chars().collect();
    let mut result = String::new();
    let mut i = 0;
    let mut next_check = 0;
    while i < chars.len() {
        if i >= next_check {
            crate::cancellation::check().ok()?;
            next_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = super::skip_quoted(&chars, i)?;
            result.extend(&chars[i..end]);
            i = end;
        } else if let Some(end) = super::skip_comment(&chars, i).ok()? {
            result.push(' ');
            i = end;
        } else {
            result.push(chars[i]);
            i += 1;
        }
    }
    Some(result)
}

fn order_direction(order: &str) -> (&str, &str) {
    let order = order.trim();
    let words: Vec<_> = order.split_whitespace().collect();
    let mut end = words.len();
    if end >= 2
        && words[end - 2].eq_ignore_ascii_case("NULLS")
        && (words[end - 1].eq_ignore_ascii_case("FIRST")
            || words[end - 1].eq_ignore_ascii_case("LAST"))
    {
        end -= 2;
    }
    if end > 0
        && (words[end - 1].eq_ignore_ascii_case("ASC")
            || words[end - 1].eq_ignore_ascii_case("DESC"))
    {
        end -= 1;
    }
    if end == words.len() {
        return (order, "");
    }
    let start = order.rfind(words[end]).unwrap();
    (order[..start].trim_end(), &order[start..])
}

fn rewrite_aggregate_arithmetic(sql: &str) -> Option<String> {
    if !has_aggregate(sql) {
        return None;
    }
    let (prefix, select) = super::clause(sql, "SELECT")?;
    let (projection, from) = super::clause(select, "FROM")?;
    let wrapped = format!("({projection})");
    let chars: Vec<char> = wrapped.chars().collect();
    let (items, _) = super::function_args(&chars, 0).ok()?;
    let aliases: Vec<_> = items
        .iter()
        .filter_map(|item| {
            super::clause(item, "AS")
                .map(|(expr, alias)| (expr.trim().to_string(), alias.trim().to_string()))
        })
        .collect();
    let sql_lower = sql.to_ascii_lowercase();
    let mut changed = false;
    let projected = items.clone();
    let mut items = items
        .iter()
        .map(|item| {
            if let Some(rewritten) =
                aggregate_expression(item).or_else(|| rewrite_case_window(item))
            {
                changed = true;
                rewritten
            } else {
                item.clone()
            }
        })
        .collect::<Vec<_>>();
    let mut from = from.to_string();
    let mut order_projection: Vec<String> = Vec::new();
    let mut outer_order = String::new();
    if let Some((before, order)) = super::clause(&from, "ORDER BY") {
        let (order, limit) = super::clause(order, "LIMIT")
            .map_or((order, String::new()), |(order, limit)| {
                (order, format!(" LIMIT {limit}"))
            });
        let order = if order.contains("/*") || order.contains("--") || order.contains('#') {
            without_comments(order)?
        } else {
            order.to_string()
        };
        let terms = crate::lexer::split_list(&order).ok()?;
        let wrap_order = terms
            .iter()
            .any(|term| aggregate_expression(order_direction(term).0).is_some());
        let mut rewritten_terms = Vec::new();
        for term in terms {
            let (value, direction) = order_direction(&term);
            if let Some((_, alias)) = aliases
                .iter()
                .find(|(expr, _)| expr.eq_ignore_ascii_case(value))
            {
                rewritten_terms.push(format!("{alias} {direction}"));
            } else if wrap_order
                && !aliases
                    .iter()
                    .any(|(_, alias)| alias.eq_ignore_ascii_case(value))
                && (value.contains('.')
                    || !projected
                        .iter()
                        .any(|item| item.trim().eq_ignore_ascii_case(value)))
                && !value.bytes().all(|c| c.is_ascii_digit())
            {
                let expr = aggregate_expression(value).unwrap_or_else(|| value.to_string());
                let mut alias = format!("__bq_order_value{}", order_projection.len());
                while sql_lower.contains(&alias) {
                    alias.push('_');
                }
                items.push(format!("{expr} AS {alias}"));
                rewritten_terms.push(format!("{alias} {direction}"));
                order_projection.push(alias);
            } else {
                rewritten_terms.push(term.to_string());
            }
        }
        if !order_projection.is_empty() {
            outer_order = format!(" ORDER BY {}{limit}", rewritten_terms.join(", "));
            from = before.to_string();
            changed = true;
        } else if rewritten_terms.join(", ") != order {
            from = format!("{before} ORDER BY {}{limit}", rewritten_terms.join(", "));
            changed = true;
        }
    }
    if let Some((before, having)) = super::clause(&from, "HAVING") {
        let (predicate, suffix) =
            super::clause(having, "ORDER BY").map_or((having, None), |(p, o)| (p, Some(o)));
        let chars: Vec<char> = predicate.chars().collect();
        let mut depth = 0usize;
        let mut op = None;
        for (i, c) in chars.iter().enumerate() {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                '=' | '<' | '>' if depth == 0 => {
                    op = Some(i);
                    break;
                }
                _ => {}
            }
        }
        if let Some(index) = op {
            let left: String = chars[..index].iter().collect();
            let right: String = chars[index..].iter().collect();
            if let Some((_, alias)) = aliases
                .iter()
                .find(|(expr, _)| expr.eq_ignore_ascii_case(left.trim()))
            {
                if !sql.to_ascii_uppercase().contains(" OVER") {
                    let order = suffix.map_or_else(String::new, |s| format!(" ORDER BY {s}"));
                    let (projection, order) = if !order_projection.is_empty() {
                        (
                            format!("* EXCLUDE ({})", order_projection.join(", ")),
                            outer_order.clone(),
                        )
                    } else {
                        (String::from("*"), order)
                    };
                    return Some(format!(
                        "{prefix} SELECT {projection} FROM (SELECT {} FROM {before}) AS __bq_aggregate WHERE {alias} {right}{order}",
                        items.join(", ")
                    ));
                }
                from = format!(
                    "{before} HAVING {alias} {right}{}",
                    suffix.map_or_else(String::new, |s| format!(" ORDER BY {s}"))
                );
                changed = true;
            } else if !sql.to_ascii_uppercase().contains(" OVER")
                && !has_aggregate(&right)
                && let Some(left) = aggregate_expression(&left)
            {
                let mut alias = String::from("__bq_having_value");
                while sql_lower.contains(&alias) {
                    alias.push('_');
                }
                let order = if let Some(order) = suffix {
                    let (order, direction) = order_direction(order);
                    if order.eq_ignore_ascii_case(&left) {
                        format!(" ORDER BY {alias} {direction}")
                    } else if aliases
                        .iter()
                        .any(|(_, name)| name.eq_ignore_ascii_case(order))
                        || items
                            .iter()
                            .any(|item| item.trim().eq_ignore_ascii_case(order))
                    {
                        format!(" ORDER BY {order} {direction}")
                    } else {
                        return None;
                    }
                } else {
                    outer_order.clone()
                };
                let mut excluded = Vec::from([alias.clone()]);
                excluded.extend(order_projection.iter().cloned());
                return Some(format!(
                    "{prefix} SELECT * EXCLUDE ({}) FROM (SELECT {}, {left} AS {alias} FROM {before}) AS __bq_having WHERE {alias} {right}{order}",
                    excluded.join(", "),
                    items.join(", ")
                ));
            }
        }
    }
    if !order_projection.is_empty() {
        return Some(format!(
            "{prefix} SELECT * EXCLUDE ({}) FROM (SELECT {} FROM {from}) AS __bq_ordered{outer_order}",
            order_projection.join(", "),
            items.join(", ")
        ));
    }
    changed.then(|| {
        let separator = if prefix.is_empty() { "" } else { "\n" };
        format!("{prefix}{separator}SELECT {} FROM {from}", items.join(", "))
    })
}

fn rewrite_case_window(item: &str) -> Option<String> {
    if !item.trim_start().to_ascii_uppercase().starts_with("CASE ")
        || item.to_ascii_uppercase().matches("CASE ").count() != 1
    {
        return None;
    }
    let (before, after) = super::clause(item, "THEN")?;
    let (value, rest) = super::clause(after, "ELSE")?;
    let rewritten = aggregate_expression(value.trim())?;
    Some(format!("{before} THEN {rewritten} ELSE {rest}"))
}

pub(crate) fn rewrite(sql: String) -> String {
    let sql =
        if has_aggregate(&sql) && (sql.contains("/*") || sql.contains("--") || sql.contains('#')) {
            without_comments(&sql).unwrap_or(sql)
        } else {
            sql
        };
    let sql = rewrite_window_groups(&sql, 0).unwrap_or(sql);
    rewrite_aggregate_arithmetic(&sql).unwrap_or(sql)
}

fn wrap_window_value(value: &str, function: &str) -> Option<String> {
    if !value.starts_with("list_transform([struct_pack(") {
        return None;
    }
    let (head, tail) = value.split_once(", lambda bq_values: ")?;
    let body = tail.strip_suffix(")[1]")?;
    if head.matches("list_transform(").count() != 1 {
        return None;
    }
    Some(format!("{head}, lambda bq_values: {function}({body}))[1]"))
}

fn rewrite_window_groups(sql: &str, depth: usize) -> Option<String> {
    crate::cancellation::check().ok()?;
    if depth > 64 || !sql.to_ascii_uppercase().contains("OVER") {
        return None;
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut changed = false;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check().ok()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if let Some(end) = super::skip_comment(&chars, i).ok()? {
            out.extend(chars[i..end].iter());
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            let end = super::skip_quoted(&chars, i)?;
            out.extend(chars[i..end].iter());
            i = end;
        } else if chars[i] == '-'
            && out
                .trim_end()
                .chars()
                .next_back()
                .is_none_or(|c| matches!(c, '(' | ',' | '+' | '-' | '*' | '/'))
            || chars[i] == '-'
                && out.split_whitespace().next_back().is_some_and(|word| {
                    ["SELECT", "THEN", "ELSE"]
                        .iter()
                        .any(|k| word.eq_ignore_ascii_case(k))
                })
        {
            let mut start = i + 1;
            while chars.get(start).is_some_and(|c| c.is_whitespace()) {
                start += 1;
            }
            if let Some(name) = [
                "bq_internal.`window_numeric_sum`",
                "bq_internal.\"window_numeric_sum\"",
            ]
            .into_iter()
            .find(|name| {
                chars
                    .get(start..start + name.len())
                    .is_some_and(|value| value.iter().copied().eq(name.chars()))
            }) && chars.get(start + name.len()) == Some(&'(')
            {
                let end = super::function_args(&chars, start + name.len()).ok()?.1;
                let value: String = chars[start..end].iter().collect();
                out.push_str(&format!("list_transform([{value}], lambda v: -v)[1]"));
                i = end;
                changed = true;
            } else {
                out.push('-');
                i += 1;
            }
        } else if chars[i] == '(' {
            let (_, end) = super::function_args(&chars, i).ok()?;
            let inner: String = chars[i + 1..end - 1].iter().collect();
            let nested = rewrite_window_groups(&inner, depth + 1).unwrap_or(inner.clone());
            let rewritten = aggregate_expression(&nested).unwrap_or(nested);
            changed |= rewritten != inner;
            let before_minus = out.strip_suffix('-').map(str::trim_end);
            let unary = before_minus.is_some_and(|before| {
                before
                    .chars()
                    .next_back()
                    .is_none_or(|c| matches!(c, '(' | ',' | '+' | '-' | '*' | '/'))
                    || before.split_whitespace().last().is_some_and(|word| {
                        ["SELECT", "THEN", "ELSE"]
                            .iter()
                            .any(|k| word.eq_ignore_ascii_case(k))
                    })
            });
            let abs_name = ["bq_internal.`big_abs`", "bq_internal.\"big_abs\""]
                .into_iter()
                .find(|name| {
                    out.strip_suffix(name).is_some_and(|before| {
                        before
                            .chars()
                            .next_back()
                            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
                    })
                });
            let wrapped_abs =
                abs_name.and_then(|_| wrap_window_value(&rewritten, "bq_internal.`big_abs`"));
            if rewritten != inner
                && let (Some(abs_name), Some(wrapped)) = (abs_name, wrapped_abs)
            {
                out.truncate(out.len() - abs_name.len());
                out.push_str(&wrapped);
            } else if unary && rewritten != inner {
                out.pop();
                out.push_str(&wrap_window_value(&rewritten, "-").unwrap_or_else(|| {
                    format!("list_transform([({rewritten})], lambda v: -v)[1]")
                }));
            } else {
                out.push('(');
                out.push_str(&rewritten);
                out.push(')');
            }
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    changed.then_some(out)
}
