use crate::lexer::{skip_comment, skip_quoted};
use alloc::{borrow::Cow, format, string::String, vec::Vec};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    crate::cancellation::check()?;
    if !sql.contains("|>") {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut i = 0;
    let mut end = chars.len();
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = skip_comment(&chars, i)? {
            i = end;
        } else if chars[i] == '(' || chars[i] == '[' {
            depth += 1;
            i += 1;
        } else if chars[i] == ')' || chars[i] == ']' {
            depth = depth.saturating_sub(1);
            i += 1;
        } else if depth == 0 && chars[i] == '|' && chars.get(i + 1) == Some(&'>') {
            if parts.len() >= 64 {
                return Err("pipe stage limit exceeded");
            }
            parts.push(chars[start..i].iter().collect::<String>());
            i += 2;
            start = i;
        } else if depth == 0 && chars[i] == ';' {
            let mut tail = i + 1;
            while tail < chars.len() {
                if chars[tail].is_whitespace() {
                    tail += 1;
                } else if let Some(next) = skip_comment(&chars, tail)? {
                    tail = next;
                } else {
                    return Ok(Cow::Borrowed(sql));
                }
            }
            end = i;
            break;
        } else {
            i += 1;
        }
    }
    if parts.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    parts.push(chars[start..end].iter().collect());
    let first = parts[0].trim();
    let query = if first
        .get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("FROM"))
    {
        format!("SELECT * {first}")
    } else {
        String::from(first)
    };
    let mut wrappers = Vec::new();
    for part in &parts[1..] {
        let stage = part.trim();
        let end = stage.find(char::is_whitespace).unwrap_or(stage.len());
        let (kind, rest) = stage.split_at(end);
        let rest = rest.trim();
        if kind.eq_ignore_ascii_case("DISTINCT") && rest.is_empty() {
            wrappers.push((String::from("SELECT DISTINCT * FROM ("), String::new()));
            continue;
        }
        if rest.is_empty() {
            return Ok(Cow::Borrowed(sql));
        }
        if kind.eq_ignore_ascii_case("SELECT") {
            wrappers.push((format!("SELECT {rest}\nFROM ("), String::new()));
        } else if kind.eq_ignore_ascii_case("EXTEND") {
            wrappers.push((format!("SELECT *, {rest}\nFROM ("), String::new()));
        } else if kind.eq_ignore_ascii_case("DROP") {
            wrappers.push((format!("SELECT * EXCLUDE ({rest}\n) FROM ("), String::new()));
        } else if kind.eq_ignore_ascii_case("RENAME") {
            wrappers.push((format!("SELECT * RENAME ({rest}\n) FROM ("), String::new()));
        } else if kind.eq_ignore_ascii_case("WHERE") {
            wrappers.push((String::from("SELECT * FROM ("), format!(" WHERE {rest}\n")));
        } else if kind.eq_ignore_ascii_case("ORDER") || kind.eq_ignore_ascii_case("LIMIT") {
            wrappers.push((String::from("SELECT * FROM ("), format!(" {stage}\n")));
        } else {
            return Ok(Cow::Borrowed(sql));
        }
    }
    let mut output = String::new();
    for (prefix, _) in wrappers.iter().rev() {
        output.push_str(prefix);
    }
    output.push_str(&query);
    for (_, suffix) in wrappers {
        output.push_str("\n) AS __bq_pipe");
        output.push_str(&suffix);
    }
    Ok(Cow::Owned(output))
}
