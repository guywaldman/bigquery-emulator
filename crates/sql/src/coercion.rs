use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Null,
    Int,
    Numeric,
    Big,
    Float,
}

fn kind(value: &str) -> Option<Kind> {
    let v = value.trim();
    let upper = v.to_ascii_uppercase();
    if upper == "NULL" {
        return Some(Kind::Null);
    }
    for (prefix, k) in [
        ("BIGNUMERIC ", Kind::Big),
        ("BIGDECIMAL ", Kind::Big),
        ("NUMERIC ", Kind::Numeric),
        ("DECIMAL ", Kind::Numeric),
    ] {
        if upper.starts_with(prefix) {
            let rest = v[prefix.len()..].trim();
            let chars: Vec<char> = rest.chars().collect();
            if chars.first().is_some_and(|c| matches!(c, '\'' | '"'))
                && super::skip_quoted(&chars, 0) == Some(chars.len())
            {
                return Some(k);
            }
            return None;
        }
    }
    if upper.starts_with("CAST(") || upper.starts_with("SAFE_CAST(") {
        let chars: Vec<char> = v.chars().collect();
        let open = v.find('(')?;
        if super::function_args(&chars, open).ok()?.1 != chars.len() {
            return None;
        }
        for (suffix, k) in [
            (" AS BIGNUMERIC)", Kind::Big),
            (" AS BIGDECIMAL)", Kind::Big),
            (" AS NUMERIC)", Kind::Numeric),
            (" AS DECIMAL)", Kind::Numeric),
            (" AS INT64)", Kind::Int),
            (" AS FLOAT64)", Kind::Float),
        ] {
            if upper.ends_with(suffix) {
                return Some(k);
            }
        }
    }
    if v.parse::<i64>().is_ok() {
        return Some(Kind::Int);
    }
    if v.parse::<f64>().is_ok() {
        return Some(Kind::Float);
    }
    None
}

fn promote(values: &mut [String]) {
    let Some(kinds): Option<Vec<_>> = values.iter().map(|v| kind(v)).collect() else {
        return;
    };
    if !kinds.contains(&Kind::Big) {
        return;
    }
    let float = kinds.contains(&Kind::Float);
    for (value, kind) in values.iter_mut().zip(kinds) {
        if float && kind == Kind::Big {
            *value = format!("CAST({value} AS FLOAT64)");
        } else if !float && matches!(kind, Kind::Int | Kind::Numeric) {
            *value = format!("CAST({value} AS BIGNUMERIC)");
        }
    }
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(10)
        .any(|w| w.eq_ignore_ascii_case(b"BIGNUMERIC") || w.eq_ignore_ascii_case(b"BIGDECIMAL"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    fn inner(sql: &str, depth: usize) -> Result<String, &'static str> {
        if depth > 64 {
            return Err("SQL nesting limit exceeded");
        }
        let chars: Vec<char> = sql.chars().collect();
        let mut out = String::with_capacity(sql.len());
        let mut i = 0;
        while i < chars.len() {
            if let Some(end) = super::skip_comment(&chars, i)? {
                out.extend(chars[i..end].iter());
                i = end;
                continue;
            }
            if matches!(chars[i], '\'' | '"' | '`') {
                let end = super::skip_quoted(&chars, i)
                    .ok_or("unterminated quoted string or identifier")?;
                out.extend(chars[i..end].iter());
                i = end;
                continue;
            }
            if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
                let start = i;
                i += 1;
                while chars
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let mut open = i;
                while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                    open += 1;
                }
                if (word.eq_ignore_ascii_case("IF") || word.eq_ignore_ascii_case("COALESCE"))
                    && chars.get(open) == Some(&'(')
                {
                    let (args, end) = super::function_args(&chars, open)?;
                    let mut args = args
                        .iter()
                        .map(|a| inner(a, depth + 1))
                        .collect::<Result<Vec<_>, _>>()?;
                    if word.eq_ignore_ascii_case("IF") && args.len() == 3 {
                        promote(&mut args[1..]);
                    } else if word.eq_ignore_ascii_case("COALESCE") {
                        promote(&mut args);
                    }
                    out.push_str(&format!("{word}({})", args.join(", ")));
                    i = end;
                    continue;
                }
                out.push_str(&word);
                continue;
            }
            if chars[i] == '[' {
                let before = out.trim_end();
                let previous = before
                    .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or("");
                let array_context = before.chars().last().is_none_or(|c| {
                    !c.is_alphanumeric() && c != '_' && c != ')' && c != ']' && c != '>'
                }) || ["SELECT", "THEN", "ELSE", "RETURN", "IN"]
                    .iter()
                    .any(|word| previous.eq_ignore_ascii_case(word));
                if array_context {
                    let (values, end) = super::function_args(&chars, i)?;
                    let mut values = values
                        .iter()
                        .map(|a| inner(a, depth + 1))
                        .collect::<Result<Vec<_>, _>>()?;
                    promote(&mut values);
                    out.push('[');
                    out.push_str(&values.join(", "));
                    out.push(']');
                    i = end;
                    continue;
                }
            }
            out.push(chars[i]);
            i += 1;
        }
        Ok(out.to_string())
    }
    let rewritten = inner(sql, 0)?;
    Ok(Cow::Owned(simple_union(&rewritten).unwrap_or(rewritten)))
}

fn simple_union(sql: &str) -> Option<String> {
    let mut parts = Vec::new();
    let mut remaining = sql;
    while let Some((left, right)) = super::clause(remaining, "UNION ALL") {
        parts.push(left);
        remaining = right;
    }
    if parts.is_empty() {
        return None;
    }
    parts.push(remaining);
    let mut values = Vec::new();
    for part in &parts {
        let part = part.trim();
        let prefix = part.get(..6)?;
        if !prefix.eq_ignore_ascii_case("SELECT")
            || !part.get(6..)?.starts_with(char::is_whitespace)
        {
            return None;
        }
        let value = part[6..].trim();
        kind(value)?;
        values.push(value.to_string());
    }
    promote(&mut values);
    Some(
        values
            .iter()
            .map(|v| format!("SELECT {v}"))
            .collect::<Vec<_>>()
            .join(" UNION ALL "),
    )
}
