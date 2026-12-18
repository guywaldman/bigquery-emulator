use alloc::{borrow::Cow, string::String, vec::Vec};

type Pass = fn(&str) -> Result<Cow<'_, str>, &'static str>;

pub(super) fn rewrite<'a>(sql: &'a str, pass: Pass) -> Result<Cow<'a, str>, &'static str> {
    inner(sql, pass, 0, false)
}

pub(super) fn rewrite_translated<'a>(
    sql: &'a str,
    pass: Pass,
) -> Result<Cow<'a, str>, &'static str> {
    inner(sql, pass, 0, true)
}

fn inner<'a>(
    sql: &'a str,
    pass: Pass,
    depth: usize,
    translated: bool,
) -> Result<Cow<'a, str>, &'static str> {
    crate::cancellation::check()?;
    if depth > 64 {
        return Err("query nesting limit exceeded");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut changes = Vec::new();
    let mut i = 0;
    let mut next_check = 0;
    while i < chars.len() {
        if i >= next_check {
            crate::cancellation::check()?;
            next_check = i.saturating_add(1024);
        }
        if let Some(end) = crate::skip_comment(&chars, i)? {
            i = end;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i, translated).ok_or("unterminated quote")?;
            continue;
        }
        if chars[i] == '(' {
            let start = crate::recursive_sets::skip_trivia(&chars, i + 1)?;
            let end_word = (start..chars.len())
                .find(|&j| !chars[j].is_ascii_alphabetic())
                .unwrap_or(chars.len());
            let word: String = chars[start..end_word].iter().collect();
            if word.eq_ignore_ascii_case("SELECT") || word.eq_ignore_ascii_case("WITH") {
                let end = crate::lexer::parenthesis_end_with(&chars, i, |chars, start| {
                    skip_quoted(chars, start, translated)
                })?;
                let body: String = chars[i + 1..end - 1].iter().collect();
                if let Cow::Owned(value) = inner(&body, pass, depth + 1, translated)? {
                    changes.push((i + 1, end - 1, value));
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    if changes.is_empty() {
        return pass(sql);
    }
    let mut out = String::with_capacity(sql.len());
    let mut start = 0;
    for (a, b, value) in changes {
        out.extend(&chars[start..a]);
        out.push_str(&value);
        start = b;
    }
    out.extend(&chars[start..]);
    Ok(Cow::Owned(pass(&out)?.into_owned()))
}

fn skip_quoted(chars: &[char], start: usize, translated: bool) -> Option<usize> {
    if !translated {
        return crate::skip_quoted(chars, start);
    }
    let quote = chars[start];
    let mut i = start + 1;
    while i < chars.len() {
        if chars[i] == quote {
            if chars.get(i + 1) == Some(&quote) {
                i += 2;
            } else {
                return Some(i + 1);
            }
        } else {
            i += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    fn pass(sql: &str) -> Result<Cow<'_, str>, &'static str> {
        if sql.trim_start().starts_with("SELECT marker") {
            Ok(Cow::Owned(sql.replacen("marker", "changed", 1)))
        } else {
            Ok(Cow::Borrowed(sql))
        }
    }
    #[test]
    fn traverses_queries_only_and_keeps_literals_comments_and_parameters() {
        let sql =
            "SELECT (SELECT marker, ?), '(SELECT marker)' s /* (SELECT marker) */ WHERE x = ?";
        assert_eq!(
            rewrite(sql, pass).unwrap(),
            "SELECT (SELECT changed, ?), '(SELECT marker)' s /* (SELECT marker) */ WHERE x = ?"
        );
        let raw = "SELECT r'(SELECT marker)', b'(SELECT marker)', (SELECT marker), (SELECT marker)";
        assert_eq!(
            rewrite(raw, pass).unwrap(),
            "SELECT r'(SELECT marker)', b'(SELECT marker)', (SELECT changed), (SELECT changed)"
        );
        let nested = format!("SELECT {}1{}", "(".repeat(100), ")".repeat(100));
        assert_eq!(rewrite(&nested, pass).unwrap(), nested);
    }
}
