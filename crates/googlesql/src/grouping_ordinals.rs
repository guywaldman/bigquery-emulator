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

fn arithmetic_projection(value: &str) -> bool {
    let mut expect_operand = true;
    let mut saw_operator = false;
    let mut i = 0;
    let bytes = value.as_bytes();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
        } else if expect_operand && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
            {
                i += 1;
            }
            expect_operand = false;
        } else if !expect_operand && matches!(bytes[i], b'+' | b'-' | b'*' | b'/') {
            saw_operator = true;
            expect_operand = true;
            i += 1;
        } else {
            break;
        }
    }
    i == bytes.len() && saw_operator && !expect_operand
}

fn projection(value: &str) -> Option<String> {
    let value = value.trim();
    if let Some((expr, alias)) = super::clause(value, "AS")
        && ident(alias.trim())
    {
        return projection(expr);
    }
    if ident(value) || value.parse::<i64>().is_ok() {
        return Some(value.to_string());
    }
    if let Some(rest) = value.get(4..).filter(|_| {
        value
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("CAST"))
    }) && rest.starts_with('(')
        && rest.ends_with(')')
        && let Some((literal, typ)) = super::clause(&rest[1..rest.len() - 1], "AS")
        && ["TRUE", "FALSE"]
            .iter()
            .any(|v| literal.trim().eq_ignore_ascii_case(v))
        && ["INT64", "FLOAT64", "NUMERIC", "BIGNUMERIC"]
            .iter()
            .any(|v| typ.trim().eq_ignore_ascii_case(v))
    {
        return Some(value.to_string());
    }
    if arithmetic_projection(value) {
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
    aliases: &[(String, String)],
    unresolved: &mut bool,
    resolve_ordinals: bool,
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
        let replacement = if resolve_ordinals && trimmed.parse::<usize>().is_ok() {
            let index = trimmed.parse::<usize>().unwrap();
            let resolved = index
                .checked_sub(1)
                .and_then(|i| projections.get(i))
                .and_then(Option::as_ref)
                .cloned();
            *unresolved |= resolved.is_none();
            resolved
        } else if let Some((_, expression)) = aliases
            .iter()
            .find(|(alias, _)| alias.eq_ignore_ascii_case(trimmed))
        {
            Some(expression.clone())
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
                list(
                    rest,
                    projections,
                    aliases,
                    unresolved,
                    resolve_ordinals,
                    depth + 1,
                )?
                .map(|s| format!("{prefix}{s}"))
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
    let aliases: Vec<_> = items
        .iter()
        .zip(&projections)
        .filter_map(|(item, expression)| {
            let (expr, alias) = super::clause(item, "AS")?;
            let alias = alias.trim();
            if !ident(alias) || !expr.chars().any(|c| matches!(c, '+' | '-' | '*' | '/')) {
                return None;
            }
            Some((alias.to_string(), expression.as_ref()?.clone()))
        })
        .collect();
    if projections
        .iter()
        .flatten()
        .any(|p| p.len().saturating_mul(rest.len()) > 1_048_576)
    {
        return Ok(Cow::Borrowed(sql));
    }
    let mut unresolved = false;
    let ordinal_rewrite = list(rest, &projections, &[], &mut unresolved, true, 0)?;
    let rewritten = ordinal_rewrite.as_deref().unwrap_or(rest);
    if unresolved {
        return Ok(Cow::Borrowed(sql));
    }
    if aliases.iter().enumerate().any(|(i, (name, _))| {
        aliases[..i]
            .iter()
            .any(|(other, _)| other.eq_ignore_ascii_case(name))
    }) {
        return Ok(Cow::Borrowed(sql));
    }
    let alias_rewrite = list(rewritten, &projections, &aliases, &mut unresolved, false, 0)?;
    if ordinal_rewrite.is_none() && alias_rewrite.is_none() {
        return Ok(Cow::Borrowed(sql));
    }
    let rewritten = alias_rewrite.as_deref().unwrap_or(rewritten);
    Ok(Cow::Owned(format!(
        "{prefix} SELECT {projection_text} FROM {source} GROUP BY {word}{rewritten}"
    )))
}

#[cfg(test)]
mod tests {
    use super::rewrite;

    #[test]
    fn unresolved_ordinals_do_not_partially_rewrite() {
        let sql = "SELECT COALESCE(a, 1) AS b, a FROM t GROUP BY GROUPING SETS(1, 2)";
        assert_eq!(rewrite(sql).unwrap(), sql);
    }

    #[test]
    fn arithmetic_projection_is_resolved_in_grouping_sets() {
        let sql = "SELECT a + 1 AS next FROM t GROUP BY GROUPING SETS(1, a + 1)";
        let out = rewrite(sql).unwrap();
        assert!(out.contains("GROUPING SETS(a + 1,  a + 1)"), "{out}");
    }

    #[test]
    fn unsupported_projection_does_not_rewrite() {
        for expression in ["a + 1 b", "a--b", "a/*b*/c", "a + CASE WHEN b THEN c END"] {
            let sql = alloc::format!("SELECT {expression} FROM t GROUP BY GROUPING SETS(1)");
            assert_eq!(rewrite(&sql).unwrap(), sql);
        }
    }

    #[test]
    fn parenthesized_integer_expression_is_not_an_ordinal() {
        let sql = "SELECT a FROM t GROUP BY GROUPING SETS((1)+2, 1)";
        let out = rewrite(sql).unwrap();
        assert!(out.contains("(1)+2, a"), "{out}");
    }
}
