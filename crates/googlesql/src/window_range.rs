use crate::lexer::{skip_comment, skip_quoted};
use alloc::{borrow::Cow, format, string::String, vec::Vec};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(5)
        .any(|w| w.eq_ignore_ascii_case(b"RANGE"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    inner(sql, 0)
}

fn inner(sql: &str, depth: usize) -> Result<Cow<'_, str>, &'static str> {
    if depth >= 64 {
        return Err("window nesting limit exceeded");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut last = 0;
    let mut i = 0;
    let mut changed = false;
    let mut check = 0;
    while i < chars.len() {
        if i >= check {
            crate::cancellation::check()?;
            check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = skip_comment(&chars, i)? {
            i = end;
        } else if chars[i] == '(' {
            let start = i;
            i = crate::lexer::parenthesis_end(&chars, start)?;
            if !chars[start + 1..i - 1].windows(5).any(|window| {
                window
                    .iter()
                    .zip(['R', 'A', 'N', 'G', 'E'])
                    .all(|(a, b)| a.eq_ignore_ascii_case(&b))
            }) {
                continue;
            }
            let content: String = chars[start + 1..i - 1].iter().collect();
            let nested = inner(&content, depth + 1)?;
            let spec = spec(&nested).unwrap_or_else(|| nested.into_owned());
            if spec != content {
                out.extend(chars[last..start + 1].iter());
                out.push_str(&spec);
                out.push(')');
                last = i;
                changed = true;
            }
        } else {
            i += 1;
        }
    }
    if changed {
        out.extend(chars[last..].iter());
        Ok(Cow::Owned(out))
    } else {
        Ok(Cow::Borrowed(sql))
    }
}

fn spec(sql: &str) -> Option<String> {
    let (prefix, order) = super::clause(sql, "ORDER BY")?;
    if !prefix.is_empty()
        && !prefix
            .trim_start()
            .to_ascii_uppercase()
            .starts_with("PARTITION BY ")
    {
        return None;
    }
    let (key, frame) = super::clause(order, "RANGE")?;
    if !frame
        .trim_start()
        .to_ascii_uppercase()
        .starts_with("BETWEEN ")
    {
        return None;
    }
    let mut parts = key.split_ascii_whitespace();
    let expr = parts.next()?;
    if !expr
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '`')
    {
        return None;
    }
    let tail = parts.collect::<Vec<_>>();
    if tail.iter().any(|v| {
        !["ASC", "DESC", "NULLS", "FIRST", "LAST"]
            .iter()
            .any(|word| v.eq_ignore_ascii_case(word))
    }) {
        return None;
    }
    let body = frame.trim_start().get(7..)?.trim_start();
    let (first, second) = super::clause(body, "AND")?;
    let descending = tail.iter().any(|word| word.eq_ignore_ascii_case("DESC"));
    let bound = |value: &str| -> Option<String> {
        let value = value.trim();
        let (offset, direction) = value.rsplit_once(char::is_whitespace)?;
        if !direction.eq_ignore_ascii_case("PRECEDING")
            && !direction.eq_ignore_ascii_case("FOLLOWING")
        {
            return Some(value.into());
        }
        if offset.trim().eq_ignore_ascii_case("UNBOUNDED") {
            return Some(value.into());
        }
        let subtracting = direction.eq_ignore_ascii_case("PRECEDING") != descending;
        Some(format!(
            "bq_internal.`range_frame_offset`({expr}, ({}), {subtracting}) {direction}",
            offset.trim()
        ))
    };
    Some(format!(
        "{prefix} ORDER BY bq_internal.`range_frame_key`({expr}) {} RANGE BETWEEN {} AND {}",
        tail.join(" "),
        bound(first)?,
        bound(second)?
    ))
}
