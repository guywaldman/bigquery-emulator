use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn identifier(s: &str) -> bool {
    let mut c = s.chars();
    c.next()
        .is_some_and(|v| v.is_ascii_alphabetic() || v == '_')
        && c.all(|v| v.is_ascii_alphanumeric() || v == '_')
}

pub(super) fn aliases(projection: &str) -> Result<Vec<(String, String, usize)>, &'static str> {
    let chars: Vec<char> = format!("({projection})").chars().collect();
    let (items, _) = super::function_args(&chars, 0)?;
    let mut aliases = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let pair = super::clause(item, "AS").or_else(|| {
            let (expr, alias) = item.trim().rsplit_once(char::is_whitespace)?;
            (!expr
                .trim_end()
                .ends_with(['+', '-', '*', '/', '%', '=', '<', '>']))
            .then_some((expr.trim(), alias.trim()))
        });
        if let Some((expr, alias)) = pair
            && identifier(alias)
            && !expr.eq_ignore_ascii_case(alias)
        {
            aliases.push((alias.to_string(), expr.to_string(), index + 1));
        }
    }
    Ok(aliases)
}

fn output_names(
    projection: &str,
    declared: &[(String, String, usize)],
) -> Result<Option<Vec<String>>, &'static str> {
    let chars: Vec<char> = format!("({projection})").chars().collect();
    let (items, _) = super::function_args(&chars, 0)?;
    let names: Option<Vec<String>> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            declared
                .iter()
                .find(|(_, _, index)| *index == i + 1)
                .map(|(name, _, _)| name.clone())
                .or_else(|| identifier(item.trim()).then(|| item.trim().to_string()))
        })
        .collect();
    Ok(names.filter(|names| {
        !names.iter().enumerate().any(|(i, name)| {
            names[..i]
                .iter()
                .any(|other| other.eq_ignore_ascii_case(name))
        })
    }))
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    let Some((prefix, select)) = super::clause(sql, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((projection, from)) = super::clause(select, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((source, group)) = super::clause(from, "GROUP BY") else {
        return Ok(Cow::Borrowed(sql));
    };
    let group_end = [
        "HAVING",
        "QUALIFY",
        "WINDOW",
        "ORDER BY",
        "LIMIT",
        "UNION",
        "EXCEPT",
        "INTERSECT",
    ]
    .iter()
    .filter_map(|word| super::clause(group, word).map(|(before, _)| before.len()))
    .min()
    .unwrap_or(group.len());
    let (keys, suffix) = group.split_at(group_end);
    let aliases = aliases(projection)?;
    let chars: Vec<char> = format!("({keys})").chars().collect();
    let (keys, _) = super::function_args(&chars, 0)?;
    let mut changed = false;
    let keys: Vec<String> = keys
        .into_iter()
        .map(|key| {
            let matches: Vec<_> = aliases
                .iter()
                .filter(|(name, _, _)| name.eq_ignore_ascii_case(key.trim()))
                .collect();
            if matches.len() == 1 {
                changed = true;
                matches[0].2.to_string()
            } else {
                key
            }
        })
        .collect();
    if !changed {
        return Ok(Cow::Borrowed(sql));
    }
    Ok(Cow::Owned(format!(
        "{prefix} SELECT {projection} FROM {source} GROUP BY {} {suffix}",
        keys.join(", ")
    )))
}

pub(super) fn qualify(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    let Some((_, select)) = super::clause(sql, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((projection, _)) = super::clause(select, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((prefix, condition)) = super::clause(sql, "QUALIFY") else {
        return Ok(Cow::Borrowed(sql));
    };
    let end = ["ORDER BY", "LIMIT", "UNION", "EXCEPT", "INTERSECT"]
        .iter()
        .filter_map(|word| super::clause(condition, word).map(|(before, _)| before.len()))
        .min()
        .unwrap_or(condition.len());
    let (condition, suffix) = condition.split_at(end);
    if condition.to_ascii_uppercase().contains("SELECT") {
        return Ok(Cow::Borrowed(sql));
    }
    let declared = aliases(projection)?;
    if declared
        .iter()
        .any(|(_, expr, _)| expr.to_ascii_uppercase().contains("OVER"))
        && let Some(names) = output_names(projection, &declared)?
    {
        let condition_chars: Vec<char> = condition.chars().collect();
        let tokens = crate::recursive_sets::tokens(&condition_chars)?;
        let only_output = tokens.iter().all(|token| {
            names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&token.word))
                || [
                    "AND", "OR", "NOT", "IS", "NULL", "TRUE", "FALSE", "BETWEEN", "IN", "LIKE",
                ]
                .contains(&token.word.as_str())
                || condition_chars[..token.start]
                    .iter()
                    .rev()
                    .find(|c| !c.is_whitespace())
                    == Some(&'.')
                || condition_chars[token.end..]
                    .iter()
                    .find(|c| !c.is_whitespace())
                    == Some(&'(')
        });
        let uses_window = tokens.iter().any(|token| {
            declared.iter().any(|(name, expr, _)| {
                name.eq_ignore_ascii_case(&token.word) && expr.to_ascii_uppercase().contains("OVER")
            })
        });
        if only_output && uses_window {
            let trimmed = condition.trim_end();
            let (predicate, semicolon) = trimmed
                .strip_suffix(';')
                .map_or((trimmed, ""), |p| (p.trim_end(), ";"));
            return Ok(Cow::Owned(format!(
                "SELECT * FROM ({prefix}) AS __bq_qualify WHERE {predicate} {suffix}{semicolon}"
            )));
        }
    }
    let aliases: Vec<_> = declared
        .into_iter()
        .filter(|(name, expr, _)| {
            expr.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|part| part.eq_ignore_ascii_case(name))
                && expr.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || c == '_'
                        || c.is_ascii_whitespace()
                        || matches!(c, '+' | '-' | '*' | '/')
                })
        })
        .collect();
    let chars: Vec<char> = condition.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut changed = false;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = super::skip_quoted(&chars, i).ok_or("unterminated quote")?;
            out.extend(chars[i..end].iter());
            i = end;
        } else if let Some(end) = super::skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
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
            let word: String = chars[start..i].iter().collect();
            let qualified = chars[..start]
                .iter()
                .rev()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| matches!(c, '.' | '@'));
            let function = chars[i..]
                .iter()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| *c == '(');
            let matching: Vec<_> = aliases
                .iter()
                .filter(|(name, _, _)| name.eq_ignore_ascii_case(&word))
                .collect();
            if !qualified && !function && matching.len() == 1 {
                out.push_str(&format!("({})", matching[0].1));
                changed = true;
            } else {
                out.push_str(&word);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    if !changed {
        return Ok(Cow::Borrowed(sql));
    }
    Ok(Cow::Owned(format!("{prefix} QUALIFY {out} {suffix}")))
}

pub(super) fn having(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    let Some((_, select)) = super::clause(sql, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((projection, _)) = super::clause(select, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((prefix, condition)) = super::clause(sql, "HAVING") else {
        return Ok(Cow::Borrowed(sql));
    };
    let end = [
        "QUALIFY",
        "WINDOW",
        "ORDER BY",
        "LIMIT",
        "UNION",
        "EXCEPT",
        "INTERSECT",
    ]
    .iter()
    .filter_map(|word| super::clause(condition, word).map(|(before, _)| before.len()))
    .min()
    .unwrap_or(condition.len());
    let (condition, suffix) = condition.split_at(end);
    let declared = aliases(projection)?;
    let Some(names) = output_names(projection, &declared)? else {
        return Ok(Cow::Borrowed(sql));
    };
    let projection_chars: Vec<char> = projection.chars().collect();
    if crate::recursive_sets::tokens(&projection_chars)?
        .iter()
        .any(|t| t.word == "OVER")
    {
        return Ok(Cow::Borrowed(sql));
    }
    let suffix_chars: Vec<char> = suffix.chars().collect();
    for token in crate::recursive_sets::tokens(&suffix_chars)? {
        if !names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&token.word))
            && ![
                "ORDER", "BY", "ASC", "DESC", "NULLS", "FIRST", "LAST", "LIMIT", "OFFSET",
            ]
            .contains(&token.word.as_str())
        {
            return Ok(Cow::Borrowed(sql));
        }
        if suffix_chars[token.end..]
            .iter()
            .find(|c| !c.is_whitespace())
            == Some(&'(')
        {
            return Ok(Cow::Borrowed(sql));
        }
    }
    let condition_chars: Vec<char> = condition.chars().collect();
    let tokens = crate::recursive_sets::tokens(&condition_chars)?;
    let mut uses_alias = false;
    for token in tokens {
        if declared
            .iter()
            .any(|(name, _, _)| name.eq_ignore_ascii_case(&token.word))
        {
            uses_alias = true;
        }
        if names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&token.word))
            || [
                "AND", "OR", "NOT", "IS", "NULL", "TRUE", "FALSE", "BETWEEN", "IN", "LIKE",
            ]
            .contains(&token.word.as_str())
        {
            continue;
        }
        return Ok(Cow::Borrowed(sql));
    }
    if !uses_alias {
        return Ok(Cow::Borrowed(sql));
    }
    let grouped = rewrite(prefix)?;
    let trimmed = condition.trim_end();
    let (predicate, semicolon) = trimmed
        .strip_suffix(';')
        .map_or((trimmed, ""), |p| (p.trim_end(), ";"));
    Ok(Cow::Owned(format!(
        "SELECT * FROM ({grouped}) AS __bq_having WHERE {predicate} {suffix}{semicolon}"
    )))
}
