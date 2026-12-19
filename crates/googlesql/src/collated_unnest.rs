use crate::lexer::{function_args, skip_comment, skip_quoted};
use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !crate::first_keyword(sql).eq_ignore_ascii_case("SELECT")
        || !sql.to_ascii_uppercase().contains("COLLATE")
    {
        return Ok(Cow::Borrowed(sql));
    }
    let Some((projection, source)) = crate::clause(sql, "FROM") else {
        return Ok(Cow::Borrowed(sql));
    };
    if [
        "GROUP BY",
        "HAVING",
        "QUALIFY",
        "WINDOW",
        "UNION",
        "INTERSECT",
        "EXCEPT",
    ]
    .iter()
    .any(|clause| crate::clause(source, clause).is_some())
        || projection[6..].to_ascii_uppercase().contains("SELECT")
    {
        return Ok(Cow::Borrowed(sql));
    }
    let trimmed = source.trim_start();
    if !trimmed
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("UNNEST"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut open = 6;
    while chars.get(open).is_some_and(|c| c.is_whitespace()) {
        open += 1;
    }
    if chars.get(open) != Some(&'(') {
        return Ok(Cow::Borrowed(sql));
    }
    let (args, end) = function_args(&chars, open)?;
    if args.len() != 1 {
        return Ok(Cow::Borrowed(sql));
    }
    let inner = args[0].trim();
    if !inner
        .get(..9)
        .is_some_and(|s| s.eq_ignore_ascii_case("ARRAY_ZIP"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let zip_chars: Vec<char> = inner.chars().collect();
    let mut zip_open = 9;
    while zip_chars.get(zip_open).is_some_and(|c| c.is_whitespace()) {
        zip_open += 1;
    }
    if zip_chars.get(zip_open) != Some(&'(') {
        return Ok(Cow::Borrowed(sql));
    }
    let (zip_args, zip_end) = function_args(&zip_chars, zip_open)?;
    if zip_end != zip_chars.len() {
        return Ok(Cow::Borrowed(sql));
    }
    let mut rewritten = Vec::new();
    let mut bindings: Vec<(String, String)> = Vec::new();
    for arg in zip_args {
        if let Some((array, alias)) = crate::clause(&arg, "AS") {
            let alias = alias.trim();
            if !crate::valid_struct_alias(alias) {
                return Ok(Cow::Borrowed(sql));
            }
            if let Some((_, array, spec)) =
                crate::quantified::collated_like_source("NULL", array, true)?
            {
                bindings.push((alias.to_string(), spec));
                rewritten.push(format!("{array} AS {alias}"));
                continue;
            }
        }
        if arg.to_ascii_uppercase().contains("COLLATE") {
            return Ok(Cow::Borrowed(sql));
        }
        rewritten.push(arg);
    }
    if bindings.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    if projection_star(projection)? {
        return Ok(Cow::Borrowed(sql));
    }
    let tail: String = chars[end..].iter().collect();
    if identifiers(&tail, &bindings, false)?.is_some() {
        return Ok(Cow::Borrowed(sql));
    }
    let Some(projection) = identifiers(projection, &bindings, true)? else {
        return Ok(Cow::Borrowed(sql));
    };
    let (with_offset, remaining) = if tail
        .trim_start()
        .get(..11)
        .is_some_and(|s| s.eq_ignore_ascii_case("WITH OFFSET"))
    {
        (true, &tail[tail.len() - tail.trim_start().len() + 11..])
    } else {
        (false, tail.as_str())
    };
    if with_offset {
        let keyword = crate::first_keyword(remaining);
        if !keyword.is_empty()
            && ![
                "WHERE", "ORDER", "LIMIT", "JOIN", "LEFT", "RIGHT", "FULL", "CROSS", "INNER",
            ]
            .iter()
            .any(|word| keyword.eq_ignore_ascii_case(word))
        {
            return Ok(Cow::Borrowed(sql));
        }
    }
    let offset_projection = if with_offset {
        ", __bq_offset AS offset"
    } else {
        ""
    };
    let offset_clause = if with_offset {
        " WITH OFFSET AS __bq_offset"
    } else {
        ""
    };
    Ok(Cow::Owned(format!(
        "{projection} FROM (SELECT __bq_value.*{offset_projection} FROM UNNEST(ARRAY_ZIP({})) AS __bq_value{offset_clause}){remaining}",
        rewritten.join(", ")
    )))
}

fn projection_star(s: &str) -> Result<bool, &'static str> {
    let chars: Vec<char> = s.chars().collect();
    let mut depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = skip_comment(&chars, i)? {
            i = end;
        } else {
            match chars[i] {
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                '*' if depth == 0 => return Ok(true),
                _ => {}
            }
            i += 1;
        }
    }
    Ok(false)
}

fn identifiers(
    s: &str,
    bindings: &[(String, String)],
    replace: bool,
) -> Result<Option<String>, &'static str> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut found = false;
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated quote")?;
            if chars[i] == '`' {
                let name: String = chars[i + 1..end - 1].iter().collect();
                if bindings
                    .iter()
                    .any(|(binding, _)| binding.eq_ignore_ascii_case(&name))
                {
                    return if replace { Ok(None) } else { Ok(Some(out)) };
                }
            }
            out.extend(chars[i..end].iter());
            i = end;
        } else if let Some(end) = skip_comment(&chars, i)? {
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
            if let Some((_, spec)) = bindings
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&word))
            {
                if !replace {
                    return Ok(Some(out));
                }
                if chars[..start].iter().rev().find(|c| !c.is_whitespace()) == Some(&'.')
                    || chars[i..].iter().find(|c| !c.is_whitespace()) == Some(&'.')
                {
                    return Ok(None);
                }
                found = true;
                out.push_str(&format!("COLLATE({word}, {spec})"));
            } else {
                out.push_str(&word);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    if found { Ok(Some(out)) } else { Ok(None) }
}
