use crate::recursive_sets::{skip_trivia, tokens};
use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(super) fn inside_pivot(sql: &str) -> bool {
    if !sql
        .as_bytes()
        .windows(5)
        .any(|part| part.eq_ignore_ascii_case(b"PIVOT"))
    {
        return false;
    }
    let chars: Vec<char> = sql.chars().collect();
    let Ok(words) = tokens(&chars) else {
        return false;
    };
    for pivot in words.iter().filter(|word| word.word == "PIVOT").rev() {
        let Ok(open) = skip_trivia(&chars, pivot.end) else {
            continue;
        };
        if chars.get(open) != Some(&'(') {
            continue;
        }
        if super::lexer::parenthesis_end(&chars, open).is_err() {
            return true;
        }
    }
    false
}

fn identifier(value: &str) -> Option<&str> {
    let value = value.trim();
    let value = value
        .strip_prefix('`')
        .and_then(|v| v.strip_suffix('`'))
        .unwrap_or(value);
    if value.len() > 128 {
        return None;
    }
    let mut chars = value.chars();
    (chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .then_some(value)
}

fn source_column(value: &str) -> Option<&str> {
    let value = value.trim();
    if let Some(name) = identifier(value) {
        return Some(name);
    }
    if let Some((expr, alias)) = super::clause(value, "AS")
        && !expr.trim().is_empty()
    {
        return identifier(alias);
    }
    let (expr, alias) = value.rsplit_once(char::is_whitespace)?;
    let last = expr.trim_end().chars().last()?;
    if !(last.is_ascii_alphanumeric() || matches!(last, '_' | '\'' | '"' | '`' | ')' | ']')) {
        return None;
    }
    identifier(alias)
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    rewrite_nested(sql, 0)
}

fn rewrite_nested(sql: &str, depth: usize) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(5)
        .any(|w| w.eq_ignore_ascii_case(b"PIVOT"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    if depth > 64 {
        return Err("pivot nesting too deep");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = super::skip_comment(&chars, i)? {
            out.extend(&chars[i..end]);
            i = end;
        } else if matches!(chars[i], '\'' | '"' | '`') {
            let end = super::skip_quoted(&chars, i).ok_or("unterminated quote")?;
            out.extend(&chars[i..end]);
            i = end;
        } else if chars[i] == '(' {
            let end = super::lexer::parenthesis_end(&chars, i)?;
            let inner: String = chars[i + 1..end - 1].iter().collect();
            out.push('(');
            out.push_str(&rewrite_nested(&inner, depth + 1)?);
            out.push(')');
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(Cow::Owned(rewrite_top(&out)?.into_owned()))
}

fn rewrite_top(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let words = tokens(&chars)?;
    let pivots: Vec<_> = words
        .iter()
        .enumerate()
        .filter(|(_, w)| w.word == "PIVOT" && w.depth == 0)
        .collect();
    if pivots.len() != 1 {
        return Ok(Cow::Borrowed(sql));
    }
    let (index, pivot) = pivots[0];
    let open = skip_trivia(&chars, pivot.end)?;
    if chars.get(open) != Some(&'(') {
        return Ok(Cow::Borrowed(sql));
    }
    let end = super::lexer::parenthesis_end(&chars, open)?;
    let args: String = chars[open + 1..end - 1].iter().collect();
    let Some((aggregates, rest)) = super::clause(&args, "FOR") else {
        return Ok(Cow::Borrowed(sql));
    };
    let aggregate_tokens: Vec<char> = aggregates.chars().collect();
    if tokens(&aggregate_tokens)?.iter().any(|word| {
        ["RAND", "GENERATE_UUID", "NEW_UUID"].contains(&word.word.as_str())
            && skip_trivia(&aggregate_tokens, word.end)
                .ok()
                .and_then(|i| aggregate_tokens.get(i))
                == Some(&'(')
    }) {
        return Err("volatile PIVOT aggregates are unsupported");
    }
    let Some(from) = words[..index]
        .iter()
        .rev()
        .find(|w| w.depth == 0 && w.word == "FROM")
    else {
        return Ok(Cow::Borrowed(sql));
    };
    let source_start = skip_trivia(&chars, from.end)?;
    if chars.get(source_start) != Some(&'(') {
        return Ok(Cow::Borrowed(sql));
    }
    let source_end = super::lexer::parenthesis_end(&chars, source_start)?;
    let alias: String = chars[source_end..pivot.start].iter().collect();
    let alias = alias.trim();
    let alias = alias
        .strip_prefix("AS ")
        .or_else(|| alias.strip_prefix("as "))
        .unwrap_or(alias)
        .trim();
    if !alias.is_empty() && identifier(alias).is_none() {
        return Ok(Cow::Borrowed(sql));
    }
    let source: String = chars[source_start + 1..source_end - 1].iter().collect();
    let Some((prefix, select)) = super::clause(&source, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    if !prefix.trim().is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    let first_select = [
        "UNION ALL",
        "UNION DISTINCT",
        "INTERSECT DISTINCT",
        "EXCEPT DISTINCT",
    ]
    .iter()
    .filter_map(|keyword| super::clause(select, keyword).map(|(head, _)| head))
    .min_by_key(|head| head.len())
    .unwrap_or(select);
    let columns = super::clause(first_select, "FROM").map_or(first_select, |(columns, _)| columns);
    let column_chars: Vec<char> = format!("({columns})").chars().collect();
    let (column_items, _) = super::function_args(&column_chars, 0)?;
    let Some(columns): Option<Vec<_>> = column_items.iter().map(|s| source_column(s)).collect()
    else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((pivot_field, values)) = super::clause(rest, "IN") else {
        return Ok(Cow::Borrowed(sql));
    };
    if identifier(pivot_field).is_none() {
        return Ok(Cow::Borrowed(sql));
    }
    let aggregate_chars: Vec<char> = format!("({aggregates})").chars().collect();
    let (aggregate_items, _) = super::function_args(&aggregate_chars, 0)?;
    if aggregate_items.is_empty() || aggregate_items.len() > 16 {
        return Ok(Cow::Borrowed(sql));
    }
    let mut aliases = Vec::new();
    let mut sum_inputs = Vec::new();
    let mut avg_inputs = Vec::new();
    let mut array_ignore_nulls = Vec::new();
    let mut normalized = Vec::new();
    for aggregate in &aggregate_items {
        let (expr, alias) = super::clause(aggregate, "AS")
            .map_or((aggregate.as_str(), None), |(a, b)| (a, identifier(b)));
        let expr = expr.trim();
        let Some(open) = expr.find('(') else {
            return Ok(Cow::Borrowed(sql));
        };
        let sum_input = if expr[..open].trim().eq_ignore_ascii_case("SUM") {
            let chars: Vec<char> = expr.chars().collect();
            let (args, end) = super::function_args(&chars, open)?;
            if end != chars.len() || args.len() != 1 {
                return Ok(Cow::Borrowed(sql));
            }
            let input = args[0].trim();
            if input.is_empty() || super::starts_distinct(input) {
                return Ok(Cow::Borrowed(sql));
            }
            Some(input.to_string())
        } else {
            None
        };
        let avg_input = if expr[..open].trim().eq_ignore_ascii_case("AVG") {
            let chars: Vec<char> = expr.chars().collect();
            let (args, end) = super::function_args(&chars, open)?;
            if end != chars.len()
                || args.len() != 1
                || args[0].trim().is_empty()
                || super::starts_distinct(&args[0])
            {
                return Ok(Cow::Borrowed(sql));
            }
            Some(args[0].trim().to_string())
        } else {
            None
        };
        if sum_input.is_none()
            && ![
                "ANY_VALUE",
                "COUNT",
                "COUNTIF",
                "LOGICAL_AND",
                "LOGICAL_OR",
                "STRING_AGG",
                "AVG",
                "MIN",
                "MAX",
                "BIT_AND",
                "BIT_OR",
                "BIT_XOR",
                "ARRAY_AGG",
            ]
            .iter()
            .any(|s| expr[..open].trim().eq_ignore_ascii_case(s))
        {
            return Ok(Cow::Borrowed(sql));
        }
        if alias.is_none()
            && (aggregate_items.len() > 1 || super::clause(aggregate, "AS").is_some())
        {
            return Ok(Cow::Borrowed(sql));
        }
        let mut aggregate_sql = aggregate.clone();
        let mut ignore_limit = None;
        if expr[..open].trim().eq_ignore_ascii_case("ARRAY_AGG") {
            let chars: Vec<char> = expr.chars().collect();
            let (args, end) = super::function_args(&chars, open)?;
            if end != chars.len() {
                return Ok(Cow::Borrowed(sql));
            }
            let args = args.join(", ");
            let (body, limit) = super::clause(&args, "LIMIT")
                .map_or((args.as_str(), None), |(body, n)| (body, Some(n)));
            if let Some((value, order)) = super::clause(body, "IGNORE NULLS") {
                if limit.is_some_and(|n| n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit())) {
                    return Ok(Cow::Borrowed(sql));
                }
                ignore_limit = Some(limit.map(str::to_string));
                aggregate_sql = format!(
                    "ARRAY_AGG({value} {order}){}",
                    alias.map_or(String::new(), |a| format!(" AS `{a}`"))
                );
            }
        }
        aliases.push(alias.map(str::to_string));
        sum_inputs.push(sum_input);
        avg_inputs.push(avg_input);
        array_ignore_nulls.push(ignore_limit);
        normalized.push(aggregate_sql);
    }
    let value_chars: Vec<char> = values.trim().chars().collect();
    if value_chars.first() != Some(&'(') {
        return Ok(Cow::Borrowed(sql));
    }
    let (value_items, value_end) = super::function_args(&value_chars, 0)?;
    if value_chars[value_end..].iter().any(|c| !c.is_whitespace())
        || value_items.is_empty()
        || value_items.len() > 128
    {
        return Ok(Cow::Borrowed(sql));
    }
    let mut native_values: Vec<(String, String)> = Vec::new();
    let mut labels = Vec::new();
    for item in value_items {
        let (value, alias) =
            super::clause(&item, "AS").map_or((item.as_str(), None), |(a, b)| (a, identifier(b)));
        if super::clause(&item, "AS").is_some() && alias.is_none() {
            return Ok(Cow::Borrowed(sql));
        }
        let value = value.trim();
        let (key, default) = if value.eq_ignore_ascii_case("NULL") {
            ("null".to_string(), "NULL".to_string())
        } else if let Ok(n) = value.parse::<u64>() {
            (format!("n{n}"), n.to_string())
        } else if let Some(literal) = value
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .or_else(|| value.strip_prefix('"').and_then(|v| v.strip_suffix('"')))
            && identifier(literal) == Some(literal)
        {
            (format!("s{literal}"), literal.to_string())
        } else if alias.is_some() {
            (format!("e{value}"), String::new())
        } else {
            return Ok(Cow::Borrowed(sql));
        };
        let label = alias.unwrap_or(&default).to_string();
        let position = if let Some(i) = native_values.iter().position(|(k, _)| k == &key) {
            i
        } else {
            let i = native_values.len();
            native_values.push((key, value.to_string()));
            i
        };
        labels.push((
            position,
            label,
            alias.is_none() && value.parse::<u64>().is_ok(),
        ));
    }
    let mut prefix = "__bq_pivot_".to_string();
    while sql
        .as_bytes()
        .windows(prefix.len())
        .any(|w| w.eq_ignore_ascii_case(prefix.as_bytes()))
    {
        if prefix.len() > 64 {
            return Err("pivot internal name limit exceeded");
        }
        prefix.push('_');
    }
    let has_sum = sum_inputs.iter().any(Option::is_some) || avg_inputs.iter().any(Option::is_some);
    let native_aliases: Vec<_> = aliases
        .iter()
        .enumerate()
        .map(|(i, alias)| {
            alias
                .clone()
                .or_else(|| has_sum.then(|| format!("{prefix}sum_{i}")))
        })
        .collect();
    let mut native_columns = Vec::new();
    let mut hidden_columns = Vec::new();
    for i in 0..native_values.len() {
        for alias in &native_aliases {
            let native = alias
                .as_ref()
                .map_or_else(|| format!("{prefix}{i}"), |a| format!("{prefix}{i}_{a}"));
            if columns.iter().any(|c| c.eq_ignore_ascii_case(&native)) {
                return Ok(Cow::Borrowed(sql));
            }
            native_columns.push(native);
        }
        for (j, input) in sum_inputs.iter().enumerate() {
            if input.is_some() {
                hidden_columns.push(format!("{prefix}{i}_{prefix}type_{j}"));
            }
        }
        for (j, input) in avg_inputs.iter().enumerate() {
            if input.is_some() {
                for kind in ["avg_type", "avg_total", "avg_count"] {
                    hidden_columns.push(format!("{prefix}{i}_{prefix}{kind}_{j}"));
                }
            }
        }
    }
    let mut selected = Vec::new();
    let mut output_names: Vec<String> = Vec::new();
    for (position, label, numeric_default) in labels {
        for (j, alias) in aliases.iter().enumerate() {
            let output = alias.as_ref().map_or_else(
                || {
                    if numeric_default {
                        format!("_{label}")
                    } else {
                        label.clone()
                    }
                },
                |a| format!("{a}_{label}"),
            );
            if output_names.iter().any(|n| n.eq_ignore_ascii_case(&output))
                || columns
                    .iter()
                    .any(|column| column.eq_ignore_ascii_case(&output))
            {
                return Ok(Cow::Borrowed(sql));
            }
            output_names.push(output.clone());
            let native = &native_columns[position * aliases.len() + j];
            let expression = if let Some(limit) = &array_ignore_nulls[j] {
                let filtered = format!(
                    "list_filter(`{native}`, lambda __bq_pivot_item: __bq_pivot_item IS NOT NULL)"
                );
                let filtered = limit.as_ref().map_or(filtered.clone(), |n| {
                    format!("list_slice({filtered}, 1, {n})")
                });
                format!(
                    "list_extract(list_transform([{filtered}], lambda __bq_pivot_values: CASE WHEN len(__bq_pivot_values) = 0 THEN NULL ELSE __bq_pivot_values END), 1)"
                )
            } else if avg_inputs[j].is_some() {
                format!(
                    "bq_internal.`window_numeric_avg`(`{prefix}{position}_{prefix}avg_type_{j}`, `{native}`, `{prefix}{position}_{prefix}avg_total_{j}`, `{prefix}{position}_{prefix}avg_count_{j}`)"
                )
            } else if sum_inputs[j].is_some() {
                format!(
                    "bq_internal.`window_numeric_sum`(`{prefix}{position}_{prefix}type_{j}`, `{native}`)"
                )
            } else {
                format!("`{native}`")
            };
            selected.push(format!("{expression} AS `{output}`"));
        }
    }
    let in_values = native_values
        .iter()
        .enumerate()
        .map(|(i, (_, v))| format!("{v} AS {prefix}{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let excludes = native_columns
        .iter()
        .chain(&hidden_columns)
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let source: String = chars[source_start..pivot.start].iter().collect();
    let aggregates = if has_sum {
        let mut rendered = normalized
            .iter()
            .enumerate()
            .map(|(i, aggregate)| {
                if aliases[i].is_none() {
                    format!("{aggregate} AS {}", native_aliases[i].as_ref().unwrap())
                } else {
                    aggregate.clone()
                }
            })
            .collect::<Vec<_>>();
        for (i, input) in sum_inputs.iter().enumerate() {
            if let Some(input) = input {
                rendered.push(format!("ANY_VALUE({input}) AS {prefix}type_{i}"));
            }
        }
        for (i, input) in avg_inputs.iter().enumerate() {
            if let Some(input) = input {
                rendered.push(format!("ANY_VALUE({input}) AS {prefix}avg_type_{i}"));
                rendered.push(format!(
                    "SUM(bq_internal.`window_avg_input`({input})) AS {prefix}avg_total_{i}"
                ));
                rendered.push(format!("COUNT({input}) AS {prefix}avg_count_{i}"));
            }
        }
        rendered.join(", ")
    } else {
        normalized.join(", ")
    };
    let replacement = format!(
        "(SELECT * EXCLUDE ({excludes}), {} FROM {source} PIVOT({aggregates} FOR {pivot_field} IN ({in_values})))",
        selected.join(", ")
    );
    let before: String = chars[..from.end].iter().collect();
    let after: String = chars[end..].iter().collect();
    Ok(Cow::Owned(format!("{before} {replacement}{after}")))
}

#[cfg(test)]
mod tests {
    use super::rewrite;
    use alloc::format;

    #[test]
    fn leaves_nonpivot_and_unsupported_shapes_unchanged() {
        for sql in [
            "SELECT 'PIVOT(--literal)' AS s",
            "SELECT * FROM t PIVOT(SUM(v) FOR k IN (1))",
            "SELECT * FROM (SELECT x,y FROM t) PIVOT(COUNT(x) FOR y IN (-1))",
            "SELECT * FROM (SELECT x,y FROM t) PIVOT(COUNT(x) FOR y IN ('`abc`'))",
            "SELECT * FROM (SELECT x,y FROM t) PIVOT(COUNT(x) FOR y IN (' abc '))",
        ] {
            assert_eq!(rewrite(sql).unwrap(), sql);
        }
    }

    #[test]
    fn unaliased_null_pivot_has_a_named_column() {
        let sql = "SELECT * FROM (SELECT x,y FROM t) PIVOT(COUNT(x) FOR y IN (NULL))";
        assert_eq!(
            rewrite(sql).unwrap(),
            "SELECT * FROM (SELECT * EXCLUDE (`__bq_pivot_0`), `__bq_pivot_0` AS `NULL` FROM (SELECT x,y FROM t)  PIVOT(COUNT(x) FOR y IN (NULL AS __bq_pivot_0)))"
        );
    }

    #[test]
    fn comment_markers_in_literals_do_not_block_pivot() {
        let sql =
            "SELECT 'a--b' AS s, n_1 FROM (SELECT x,y FROM t) PIVOT(COUNT(x) AS n FOR y IN (1))";
        let out = rewrite(sql).unwrap();
        assert!(out.contains("'a--b'"));
        assert!(out.contains("__bq_pivot_"));
    }

    #[test]
    fn long_and_unterminated_labels_do_not_expand_or_panic() {
        let alias = "a".repeat(129);
        let sql = format!(
            "SELECT * FROM (SELECT x,y FROM t) PIVOT(COUNT(x) AS n FOR y IN (1 AS {alias}))"
        );
        assert_eq!(rewrite(&sql).unwrap(), sql);
        let invalid = "SELECT * FROM (SELECT x,y FROM t) PIVOT(COUNT(x) FOR y IN ('))";
        assert!(rewrite(invalid).is_err());
    }
}
