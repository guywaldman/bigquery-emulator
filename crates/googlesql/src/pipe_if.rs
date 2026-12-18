use crate::lexer::{parenthesis_end, skip_comment, skip_quoted};
use alloc::{borrow::Cow, string::String, vec::Vec};

fn space(chars: &[char], mut i: usize) -> Result<usize, &'static str> {
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
        } else if let Some(end) = skip_comment(chars, i)? {
            i = end;
        } else {
            break;
        }
    }
    Ok(i)
}

fn word(chars: &[char], i: usize, word: &str) -> Option<usize> {
    let n = word.len();
    let candidate = chars.get(i..i + n)?;
    if candidate
        .iter()
        .zip(word.chars())
        .all(|(a, b)| a.eq_ignore_ascii_case(&b))
        && chars
            .get(i + n)
            .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
    {
        Some(i + n)
    } else {
        None
    }
}

pub(super) fn rewrite(sql: &str, depth: usize) -> Result<Cow<'_, str>, &'static str> {
    if !sql.contains("|>") {
        return Ok(Cow::Borrowed(sql));
    }
    if depth >= 64 {
        return Err("pipe nesting limit exceeded");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut output = String::new();
    let mut last = 0;
    let mut i = 0;
    while i < chars.len() {
        if i % 1024 == 0 {
            crate::cancellation::check()?;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i).ok_or("unterminated quote")?;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            i = end;
            continue;
        }
        if chars[i] != '|' || chars.get(i + 1) != Some(&'>') {
            i += 1;
            continue;
        }
        let start = i;
        let after_pipe = space(&chars, i + 2)?;
        let Some(mut cursor) = word(&chars, after_pipe, "IF") else {
            i += 2;
            continue;
        };
        let mut selected: Option<String> = None;
        loop {
            cursor = space(&chars, cursor)?;
            let (condition, after_condition) = if let Some(end) = word(&chars, cursor, "TRUE") {
                (true, end)
            } else if let Some(end) = word(&chars, cursor, "FALSE") {
                (false, end)
            } else {
                return Ok(Cow::Borrowed(sql));
            };
            cursor = space(&chars, after_condition)?;
            let Some(end) = word(&chars, cursor, "THEN") else {
                return Ok(Cow::Borrowed(sql));
            };
            cursor = space(&chars, end)?;
            if chars.get(cursor) != Some(&'(') {
                return Ok(Cow::Borrowed(sql));
            }
            let end = parenthesis_end(&chars, cursor)?;
            let branch_start = space(&chars, cursor + 1)?;
            if chars.get(branch_start..branch_start + 2) != Some(&['|', '>']) {
                return Ok(Cow::Borrowed(sql));
            }
            if condition && selected.is_none() {
                selected = Some(chars[cursor + 1..end - 1].iter().collect());
            }
            cursor = space(&chars, end)?;
            if let Some(end) = word(&chars, cursor, "ELSEIF") {
                cursor = end;
                continue;
            }
            if let Some(end) = word(&chars, cursor, "ELSE") {
                cursor = space(&chars, end)?;
                if chars.get(cursor) != Some(&'(') {
                    return Ok(Cow::Borrowed(sql));
                }
                let end = parenthesis_end(&chars, cursor)?;
                let branch_start = space(&chars, cursor + 1)?;
                if chars.get(branch_start..branch_start + 2) != Some(&['|', '>']) {
                    return Ok(Cow::Borrowed(sql));
                }
                if selected.is_none() {
                    selected = Some(chars[cursor + 1..end - 1].iter().collect());
                }
                cursor = end;
            } else {
                cursor = end;
            }
            break;
        }
        output.extend(chars[last..start].iter());
        if let Some(branch) = selected {
            output.push_str(&rewrite(&branch, depth + 1)?);
        }
        last = cursor;
        i = cursor;
    }
    if last == 0 {
        Ok(Cow::Borrowed(sql))
    } else {
        output.extend(chars[last..].iter());
        Ok(Cow::Owned(output))
    }
}
