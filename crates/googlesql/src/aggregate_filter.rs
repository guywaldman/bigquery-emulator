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
            let aggregate = ["COUNT", "SUM", "AVG", "MIN", "MAX", "COUNTIF"]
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
