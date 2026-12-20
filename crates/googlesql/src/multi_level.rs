use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

struct Aggregate {
    name: String,
    distinct: String,
    value: String,
    keys: Vec<String>,
    prefix: String,
    suffix: String,
    nulls: &'static str,
    order: Vec<(String, &'static str)>,
    limit: Option<String>,
}

fn field(value: &str) -> bool {
    value.trim().split('.').all(|part| {
        let part = part.trim();
        let part = part
            .strip_prefix('`')
            .and_then(|s| s.strip_suffix('`'))
            .unwrap_or(part);
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn find_aggregate(value: &str) -> Result<Option<(String, String, String, String)>, &'static str> {
    let chars: Vec<char> = value.chars().collect();
    let words = crate::recursive_sets::tokens(&chars)?;
    if words.iter().any(|w| w.word == "SELECT") {
        return Ok(None);
    }
    let mut found = None;
    for word in words {
        if !["SUM", "AVG", "MIN", "MAX", "COUNT", "ARRAY_AGG"].contains(&word.word.as_str()) {
            continue;
        }
        let open = crate::recursive_sets::skip_trivia(&chars, word.end)?;
        if chars.get(open) != Some(&'(') {
            continue;
        }
        let end = crate::lexer::parenthesis_end(&chars, open)?;
        let arg: String = chars[open + 1..end - 1].iter().collect();
        if crate::clause(&arg, "GROUP BY").is_none() {
            continue;
        }
        if found.is_some() {
            return Ok(None);
        }
        found = Some((
            word.word,
            arg,
            chars[..word.start].iter().collect(),
            chars[end..].iter().collect(),
        ));
    }
    Ok(found)
}

fn simple_alias(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return true;
    }
    let alias = if value.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("AS"))
        && value.as_bytes().get(2).is_some_and(u8::is_ascii_whitespace)
    {
        value[2..].trim()
    } else {
        value
    };
    field(alias) && !alias.contains('.')
}

fn simple_aggregate(value: &str) -> bool {
    let chars: Vec<char> = value.trim().chars().collect();
    let Ok(words) = crate::recursive_sets::tokens(&chars) else {
        return false;
    };
    let Some(first) = words.first() else {
        return false;
    };
    if first.start != 0
        || ![
            "SUM",
            "AVG",
            "MIN",
            "MAX",
            "COUNT",
            "COUNTIF",
            "ANY_VALUE",
            "ARRAY_AGG",
            "STRING_AGG",
        ]
        .contains(&first.word.as_str())
    {
        return false;
    }
    let Ok(open) = crate::recursive_sets::skip_trivia(&chars, first.end) else {
        return false;
    };
    chars.get(open) == Some(&'(')
        && crate::lexer::parenthesis_end(&chars, open).ok() == Some(chars.len())
        && !words.iter().any(|word| {
            ["RAND", "GENERATE_UUID", "NEW_UUID"].contains(&word.word.as_str())
                && crate::recursive_sets::skip_trivia(&chars, word.end)
                    .ok()
                    .and_then(|i| chars.get(i))
                    == Some(&'(')
        })
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(8)
        .any(|w| w.eq_ignore_ascii_case(b"GROUP BY"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    if crate::recursive_sets::tokens(&sql.chars().collect::<Vec<_>>())?
        .iter()
        .any(|word| word.word == "COLLATE")
    {
        return Ok(Cow::Borrowed(sql));
    }
    let Some((prefix, select)) = crate::clause(sql, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((projection, from)) = crate::clause(select, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    if [
        "HAVING",
        "QUALIFY",
        "WINDOW",
        "LIMIT",
        "UNION",
        "INTERSECT",
        "EXCEPT",
    ]
    .iter()
    .any(|word| crate::clause(from, word).is_some())
    {
        return Ok(Cow::Borrowed(sql));
    }
    let (from, order) = crate::clause(from, "ORDER BY").map_or((from, None), |(f, o)| (f, Some(o)));
    if let Some(order) = order {
        let chars: Vec<char> = format!("({}\n)", order.trim().trim_end_matches(';'))
            .chars()
            .collect();
        let (terms, _) = crate::function_args(&chars, 0)?;
        for term in terms {
            let mut words = term.split_ascii_whitespace();
            let Some(key) = words.next() else {
                return Ok(Cow::Borrowed(sql));
            };
            if !(field(key) || key.bytes().all(|c| c.is_ascii_digit()))
                || words.any(|word| {
                    !["ASC", "DESC", "NULLS", "FIRST", "LAST"]
                        .iter()
                        .any(|valid| word.eq_ignore_ascii_case(valid))
                })
            {
                return Ok(Cow::Borrowed(sql));
            }
        }
    }
    let (source, outer_group) =
        crate::clause(from, "GROUP BY").map_or((from, None), |(f, g)| (f, Some(g)));
    let source = source.trim().trim_end_matches(';').trim_end();
    let chars: Vec<char> = format!("({projection})").chars().collect();
    let (items, _) = crate::function_args(&chars, 0)?;
    if items.is_empty() || items.len() > 64 {
        return Ok(Cow::Borrowed(sql));
    }
    let mut parsed = Vec::new();
    let mut grouped = Vec::new();
    for item in &items {
        if let Some((name, arg, item_prefix, item_suffix)) = find_aggregate(item)?
            && let Some((inner, keys)) = crate::clause(&arg, "GROUP BY")
        {
            let suffix = if item_prefix.trim().is_empty() {
                item_suffix.as_str()
            } else if item_prefix.trim().eq_ignore_ascii_case("ARRAY_LENGTH(") {
                let Some(suffix) = item_suffix.trim_start().strip_prefix(')') else {
                    return Ok(Cow::Borrowed(sql));
                };
                suffix
            } else {
                return Ok(Cow::Borrowed(sql));
            };
            if !simple_alias(suffix) {
                return Ok(Cow::Borrowed(sql));
            }
            let (distinct, inner) = if crate::starts_distinct(inner) {
                ("DISTINCT ", inner.trim_start()[8..].trim_start())
            } else {
                ("", inner)
            };
            let (inner, nulls) = if let Some((value, tail)) = crate::clause(inner, "IGNORE NULLS") {
                if !name.eq_ignore_ascii_case("ARRAY_AGG") || !tail.is_empty() {
                    return Ok(Cow::Borrowed(sql));
                }
                (value, " IGNORE NULLS")
            } else if let Some((value, tail)) = crate::clause(inner, "RESPECT NULLS") {
                if !name.eq_ignore_ascii_case("ARRAY_AGG") || !tail.is_empty() {
                    return Ok(Cow::Borrowed(sql));
                }
                (value, " RESPECT NULLS")
            } else {
                (inner, "")
            };
            let (keys, limit) =
                crate::clause(keys, "LIMIT").map_or((keys, None), |(a, b)| (a, Some(b.trim())));
            let (keys, order) =
                crate::clause(keys, "ORDER BY").map_or((keys, None), |(a, b)| (a, Some(b)));
            if crate::clause(keys, "HAVING").is_some()
                || (!name.eq_ignore_ascii_case("ARRAY_AGG") && (order.is_some() || limit.is_some()))
                || limit.is_some_and(|n| n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()))
            {
                return Ok(Cow::Borrowed(sql));
            }
            let mut ordering = Vec::new();
            if let Some(order) = order {
                let chars: Vec<char> = format!("({order})").chars().collect();
                let (terms, _) = crate::function_args(&chars, 0)?;
                for term in terms {
                    let trimmed = term.trim();
                    let (expr, direction) = if trimmed.len() > 5
                        && trimmed
                            .get(trimmed.len() - 5..)
                            .is_some_and(|s| s.eq_ignore_ascii_case(" DESC"))
                    {
                        (trimmed[..trimmed.len() - 5].trim(), " DESC")
                    } else if trimmed.len() > 4
                        && trimmed
                            .get(trimmed.len() - 4..)
                            .is_some_and(|s| s.eq_ignore_ascii_case(" ASC"))
                    {
                        (trimmed[..trimmed.len() - 4].trim(), " ASC")
                    } else {
                        (trimmed, "")
                    };
                    if expr.is_empty() || expr.to_ascii_uppercase().contains("NULLS ") {
                        return Ok(Cow::Borrowed(sql));
                    }
                    ordering.push((expr.to_string(), direction));
                }
            }
            let inner_chars: Vec<char> = inner.chars().collect();
            let words = crate::recursive_sets::tokens(&inner_chars)?;
            if words
                .iter()
                .any(|w| matches!(w.word.as_str(), "SELECT" | "OVER" | "GROUP"))
                || !words.iter().any(|w| {
                    [
                        "SUM",
                        "AVG",
                        "MIN",
                        "MAX",
                        "COUNT",
                        "COUNTIF",
                        "ANY_VALUE",
                        "ARRAY_AGG",
                        "STRING_AGG",
                    ]
                    .contains(&w.word.as_str())
                        && crate::recursive_sets::skip_trivia(&inner_chars, w.end)
                            .ok()
                            .and_then(|i| inner_chars.get(i))
                            == Some(&'(')
                })
            {
                return Ok(Cow::Borrowed(sql));
            }
            let chars: Vec<char> = format!("({keys})").chars().collect();
            let (keys, _) = crate::function_args(&chars, 0)?;
            if keys.is_empty() || keys.iter().any(|k| !field(k)) {
                return Ok(Cow::Borrowed(sql));
            }
            parsed.push(Aggregate {
                name: name.to_string(),
                distinct: distinct.to_string(),
                value: inner.to_string(),
                keys,
                prefix: item_prefix,
                suffix: item_suffix,
                nulls,
                order: ordering,
                limit: limit.map(str::to_string),
            });
            grouped.push(None);
        } else {
            if !field(item) {
                return Ok(Cow::Borrowed(sql));
            }
            grouped.push(Some(item.trim().to_string()));
        }
    }
    if parsed.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    let outer_keys = if outer_group.is_some_and(|group| {
        group
            .trim()
            .trim_end_matches(';')
            .trim()
            .eq_ignore_ascii_case("ALL")
    }) {
        grouped.iter().flatten().cloned().collect()
    } else if let Some(group) = outer_group {
        let group = group.trim().trim_end_matches(';').trim();
        let chars: Vec<char> = format!("({group})").chars().collect();
        let (keys, _) = crate::function_args(&chars, 0)?;
        let mut out = Vec::new();
        for key in keys {
            let key = key.trim();
            let resolved = if let Ok(i) = key.parse::<usize>() {
                grouped
                    .get(i.checked_sub(1).unwrap_or(usize::MAX))
                    .and_then(Option::as_ref)
                    .map(String::as_str)
            } else if field(key) {
                Some(key)
            } else {
                None
            };
            let Some(resolved) = resolved else {
                return Ok(Cow::Borrowed(sql));
            };
            out.push(resolved.to_string());
        }
        out
    } else {
        Vec::new()
    };
    if grouped
        .iter()
        .flatten()
        .any(|g| !outer_keys.iter().any(|k| k.eq_ignore_ascii_case(g)))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let mut prefix_name = "__bq_multilevel_".to_string();
    let lower = sql.to_ascii_lowercase();
    while lower.contains(&prefix_name) {
        if prefix_name.len() >= 64 {
            return Err("multi-level aggregate internal name limit exceeded");
        }
        prefix_name.push('_');
    }
    let mut inner_select = Vec::new();
    for (i, key) in outer_keys.iter().enumerate() {
        inner_select.push(format!("{key} AS {prefix_name}key_{i}"));
    }
    for (i, aggregate) in parsed.iter().enumerate() {
        inner_select.push(format!("{} AS {prefix_name}value_{i}", aggregate.value));
        for (j, (expr, _)) in aggregate.order.iter().enumerate() {
            if !expr.trim().eq_ignore_ascii_case(aggregate.value.trim()) {
                inner_select.push(format!("{expr} AS {prefix_name}order_{i}_{j}"));
            }
        }
    }
    let mut keys = outer_keys.clone();
    for key in parsed.iter().flat_map(|aggregate| &aggregate.keys) {
        if !keys
            .iter()
            .any(|old| old.trim().eq_ignore_ascii_case(key.trim()))
        {
            if keys.iter().any(|old| {
                old.contains('.') != key.contains('.')
                    && old
                        .rsplit('.')
                        .next()
                        .unwrap_or(old)
                        .eq_ignore_ascii_case(key.rsplit('.').next().unwrap_or(key))
            }) {
                return Ok(Cow::Borrowed(sql));
            }
            keys.push(key.clone());
        }
    }
    if keys.len() > 32 {
        return Ok(Cow::Borrowed(sql));
    }
    let groups: Vec<Vec<String>> = parsed
        .iter()
        .map(|aggregate| {
            let mut group = outer_keys.clone();
            for key in &aggregate.keys {
                if !group
                    .iter()
                    .any(|old| old.trim().eq_ignore_ascii_case(key.trim()))
                {
                    group.push(key.clone());
                }
            }
            group
        })
        .collect();
    let mut distinct_groups: Vec<Vec<String>> = Vec::new();
    for group in &groups {
        if !distinct_groups.iter().any(|old| {
            old.len() == group.len()
                && old.iter().all(|key| {
                    group
                        .iter()
                        .any(|v| v.trim().eq_ignore_ascii_case(key.trim()))
                })
        }) {
            distinct_groups.push(group.clone());
        }
    }
    let multiple_groups = distinct_groups.len() > 1;
    if multiple_groups
        && parsed.iter().any(|aggregate| {
            !simple_aggregate(&aggregate.value)
                || aggregate
                    .order
                    .iter()
                    .any(|(expr, _)| !field(expr) && !simple_aggregate(expr))
        })
    {
        return Ok(Cow::Borrowed(sql));
    }
    if multiple_groups {
        inner_select.push(format!(
            "GROUPING_ID({}) AS {prefix_name}tag",
            keys.join(", ")
        ));
    }
    let group_clause = if multiple_groups {
        format!(
            "GROUPING SETS ({})",
            distinct_groups
                .iter()
                .map(|group| format!("({})", group.join(", ")))
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else {
        keys.join(", ")
    };
    let mut outer_select = Vec::new();
    let mut index = 0;
    for group in grouped {
        if let Some(group) = group {
            let Some(i) = outer_keys
                .iter()
                .position(|k| k.eq_ignore_ascii_case(&group))
            else {
                return Ok(Cow::Borrowed(sql));
            };
            let name = group.rsplit('.').next().unwrap_or(&group);
            outer_select.push(format!("{prefix_name}key_{i} AS {name}"));
        } else {
            let aggregate = &parsed[index];
            let order = if aggregate.order.is_empty() {
                String::new()
            } else {
                format!(
                    " ORDER BY {}",
                    aggregate
                        .order
                        .iter()
                        .enumerate()
                        .map(|(j, (expr, dir))| {
                            if expr.trim().eq_ignore_ascii_case(aggregate.value.trim()) {
                                format!("{prefix_name}value_{index}{dir}")
                            } else {
                                format!("{prefix_name}order_{index}_{j}{dir}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            let limit = aggregate
                .limit
                .as_ref()
                .map_or(String::new(), |n| format!(" LIMIT {n}"));
            let condition = multiple_groups.then(|| {
                let tag = keys.iter().fold(0u64, |tag, key| {
                    (tag << 1)
                        | u64::from(
                            !groups[index]
                                .iter()
                                .any(|present| present.trim().eq_ignore_ascii_case(key.trim())),
                        )
                });
                format!("{prefix_name}tag = {tag}")
            });
            let value = if let Some(condition) = &condition
                && !aggregate.name.eq_ignore_ascii_case("ARRAY_AGG")
            {
                format!("CASE WHEN {condition} THEN {prefix_name}value_{index} END")
            } else {
                format!("{prefix_name}value_{index}")
            };
            let filter = if aggregate.name.eq_ignore_ascii_case("ARRAY_AGG") {
                condition.map_or(String::new(), |c| format!(" FILTER (WHERE {c})"))
            } else {
                String::new()
            };
            outer_select.push(format!(
                "{}{}({}{value}{}{order}{limit}){filter}{}",
                aggregate.prefix,
                aggregate.name,
                aggregate.distinct,
                aggregate.nulls,
                aggregate.suffix
            ));
            index += 1;
        }
    }
    let group = if outer_keys.is_empty() {
        String::new()
    } else {
        format!(
            " GROUP BY {}",
            (0..outer_keys.len())
                .map(|i| format!("{prefix_name}key_{i}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let order = order.map_or(String::new(), |o| format!(" ORDER BY {o}"));
    Ok(Cow::Owned(format!(
        "{prefix} SELECT {} FROM (SELECT {} FROM {source} GROUP BY {}){group}{order}",
        outer_select.join(", "),
        inner_select.join(", "),
        group_clause
    )))
}
