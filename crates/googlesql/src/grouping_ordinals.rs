use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn ident(value: &str) -> bool {
    let mut chars = value.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn projection(value: &str) -> Option<String> {
    let value = value.trim();
    if let Some((expr, alias)) = super::clause(value, "AS")
        && ident(alias.trim())
    {
        return projection(expr);
    }
    if ident(value) {
        return Some(value.to_string());
    }
    for function in ["UPPER", "LOWER", "ABS"] {
        if value
            .get(..function.len())
            .is_some_and(|name| name.eq_ignore_ascii_case(function))
        {
            let rest = value[function.len()..].trim();
            if rest.starts_with('(') && rest.ends_with(')') && ident(rest[1..rest.len() - 1].trim())
            {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn list(
    value: &str,
    projections: &[Option<String>],
    unresolved: &mut bool,
    depth: usize,
) -> Result<Option<String>, &'static str> {
    if depth > 32 {
        return Err("grouping set nesting limit exceeded");
    }
    let chars: Vec<char> = value.chars().collect();
    let (items, end) = super::function_args(&chars, 0)?;
    let mut result = Vec::with_capacity(items.len());
    let mut changed = false;
    for item in items {
        let trimmed = item.trim();
        let replacement = if let Ok(index) = trimmed.parse::<usize>() {
            let resolved = index
                .checked_sub(1)
                .and_then(|i| projections.get(i))
                .and_then(Option::as_ref)
                .cloned();
            *unresolved |= resolved.is_none();
            resolved
        } else {
            let (prefix, rest) = ["ROLLUP", "CUBE"]
                .iter()
                .find_map(|word| {
                    trimmed
                        .get(..word.len())
                        .filter(|s| s.eq_ignore_ascii_case(word))
                        .map(|_| (&trimmed[..word.len()], trimmed[word.len()..].trim_start()))
                })
                .unwrap_or(("", trimmed));
            if rest.starts_with('(') && {
                let chars: Vec<char> = rest.chars().collect();
                super::lexer::parenthesis_end(&chars, 0).ok() == Some(chars.len())
            } {
                list(rest, projections, unresolved, depth + 1)?.map(|s| format!("{prefix}{s}"))
            } else {
                None
            }
        };
        if let Some(replacement) = replacement {
            changed = true;
            result.push(replacement);
        } else {
            result.push(item);
        }
    }
    if !changed {
        return Ok(None);
    }
    let suffix: String = chars[end..].iter().collect();
    Ok(Some(format!("({}){suffix}", result.join(", "))))
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(8)
        .any(|w| w.eq_ignore_ascii_case(b"GROUP BY"))
        || ![b"GROUPING".as_slice(), b"ROLLUP", b"CUBE"]
            .iter()
            .any(|word| {
                sql.as_bytes()
                    .windows(word.len())
                    .any(|w| w.eq_ignore_ascii_case(word))
            })
        || sql.contains("--")
        || sql.contains("/*")
    {
        return Ok(Cow::Borrowed(sql));
    }
    let Some((prefix, select)) = super::clause(sql, "SELECT") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((projection_text, from)) = super::clause(select, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    let Some((source, group)) = super::clause(from, "GROUP BY") else {
        return Ok(Cow::Borrowed(sql));
    };
    let group = group.trim_start();
    let Some(word) = ["GROUPING SETS", "ROLLUP", "CUBE"].iter().find(|word| {
        group
            .get(..word.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(word))
    }) else {
        return Ok(Cow::Borrowed(sql));
    };
    let rest = group[word.len()..].trim_start();
    if !rest.starts_with('(') {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = format!("({projection_text})").chars().collect();
    let (items, _) = super::function_args(&chars, 0)?;
    let projections: Vec<_> = items.iter().map(|item| projection(item)).collect();
    let mut unresolved = false;
    let Some(rewritten) = list(rest, &projections, &mut unresolved, 0)? else {
        return Ok(Cow::Borrowed(sql));
    };
    if unresolved {
        return Ok(Cow::Borrowed(sql));
    }
    Ok(Cow::Owned(format!(
        "{prefix} SELECT {projection_text} FROM {source} GROUP BY {word}{rewritten}"
    )))
}

#[cfg(test)]
mod tests {
    use super::rewrite;

    #[test]
    fn unresolved_ordinals_do_not_partially_rewrite() {
        let sql = "SELECT a + 1 AS b, a FROM t GROUP BY GROUPING SETS(1, 2)";
        assert_eq!(rewrite(sql).unwrap(), sql);
    }

    #[test]
    fn parenthesized_integer_expression_is_not_an_ordinal() {
        let sql = "SELECT a FROM t GROUP BY GROUPING SETS((1)+2, 1)";
        let out = rewrite(sql).unwrap();
        assert!(out.contains("(1)+2, a"), "{out}");
    }
}
