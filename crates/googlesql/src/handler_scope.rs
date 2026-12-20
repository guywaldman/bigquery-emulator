use alloc::{string::String, vec::Vec};

pub(super) fn inline_scalar(value: &str) -> Option<String> {
    let value = value.trim();
    let chars: Vec<char> = value.chars().collect();
    if chars.first()? != &'(' {
        return None;
    }
    let (parts, end) = super::function_args(&chars, 0).ok()?;
    if end != chars.len() || parts.len() != 1 {
        return None;
    }
    let select = parts[0].trim();
    let body = select.get(6..)?.trim_start();
    if !select.get(..6)?.eq_ignore_ascii_case("SELECT")
        || !select
            .as_bytes()
            .get(6)
            .is_some_and(u8::is_ascii_whitespace)
        || body.is_empty()
        || [
            "FROM",
            "WHERE",
            "GROUP BY",
            "HAVING",
            "ORDER BY",
            "LIMIT",
            "QUALIFY",
            "UNION",
            "EXCEPT",
            "INTERSECT",
            "WINDOW",
        ]
        .iter()
        .any(|clause| super::clause(body, clause).is_some())
    {
        return None;
    }
    let expression = if let Some((expression, alias)) = super::clause(body, "AS") {
        if alias.is_empty() || !alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        expression
    } else {
        if body.chars().any(char::is_whitespace)
            && body
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return None;
        }
        body
    };
    let chars: Vec<char> = expression.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            i = super::skip_quoted(&chars, i)?;
        } else if let Some(end) = super::skip_comment(&chars, i).ok()? {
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
            let mut next = i;
            while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                next += 1;
            }
            if chars.get(next) == Some(&'(') {
                let word: String = chars[start..i].iter().collect();
                if !word.eq_ignore_ascii_case("CAST") && !word.eq_ignore_ascii_case("TRY_CAST") {
                    return None;
                }
            }
        } else {
            i += 1;
        }
    }
    (!expression.is_empty()).then(|| expression.into())
}
