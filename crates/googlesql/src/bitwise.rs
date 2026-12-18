use super::lexer::{skip_comment, skip_quoted};
use alloc::{
    string::{String, ToString},
    vec::Vec,
};

pub(super) fn rewrite(sql: &str, depth: usize) -> Result<String, &'static str> {
    crate::cancellation::check()?;
    if !sql.bytes().any(|b| matches!(b, b'&' | b'|' | b'^')) {
        return Ok(sql.to_string());
    }
    if depth > 128 {
        return Err("bitwise expression nesting limit exceeded");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut part = String::new();
    let mut parts = Vec::new();
    let mut ops = Vec::new();
    let mut i = 0;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        let c = chars[i];
        if matches!(c, '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated quoted string or identifier")?;
            part.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            part.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if c == '(' || c == '[' {
            let close = if c == '(' { ')' } else { ']' };
            let start = i + 1;
            let mut j = start;
            let mut level = 1usize;
            while j < chars.len() {
                let ch = chars[j];
                if matches!(ch, '\'' | '"' | '`') {
                    j = skip_quoted(&chars, j).unwrap_or(chars.len());
                    continue;
                } else if let Some(end) = skip_comment(&chars, j)? {
                    j = end;
                    continue;
                } else if ch == c {
                    level += 1;
                } else if ch == close {
                    level -= 1;
                    if level == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if level != 0 {
                return Err("unterminated grouping");
            }
            let inner: String = chars[start..j].iter().collect();
            part.push(c);
            part.push_str(&rewrite(&inner, depth + 1)?);
            part.push(close);
            i = j + 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '.')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if matches!(
                word.to_ascii_uppercase().as_str(),
                "SELECT"
                    | "FROM"
                    | "WHERE"
                    | "AS"
                    | "AND"
                    | "OR"
                    | "NOT"
                    | "IN"
                    | "LIKE"
                    | "BETWEEN"
                    | "IS"
                    | "WHEN"
                    | "THEN"
                    | "ELSE"
                    | "END"
                    | "HAVING"
                    | "QUALIFY"
                    | "ON"
                    | "BY"
                    | "LIMIT"
                    | "OFFSET"
                    | "JOIN"
                    | "USING"
                    | "VALUES"
                    | "SET"
                    | "RETURNING"
                    | "UNION"
            ) {
                flush_bitwise(&mut out, &mut part, &mut parts, &mut ops)?;
                out.push_str(&word);
            } else {
                part.push_str(&word);
            }
            continue;
        }
        if c == '|' && chars.get(i + 1) == Some(&'|') {
            part.push_str("||");
            i += 2;
            continue;
        }
        if matches!(c, '|' | '^' | '&') {
            parts.push(core::mem::take(&mut part));
            ops.push(c);
            i += 1;
            continue;
        }
        if matches!(c, ',' | ';' | '=' | '!' | '<' | '>') {
            if (c == '<' || c == '>') && chars.get(i + 1) == Some(&c) {
                part.push(c);
                part.push(c);
                i += 2;
                continue;
            }
            flush_bitwise(&mut out, &mut part, &mut parts, &mut ops)?;
            out.push(c);
            i += 1;
            continue;
        }
        part.push(c);
        i += 1;
    }
    flush_bitwise(&mut out, &mut part, &mut parts, &mut ops)?;
    Ok(out)
}
fn flush_bitwise(
    out: &mut String,
    part: &mut String,
    parts: &mut Vec<String>,
    ops: &mut Vec<char>,
) -> Result<(), &'static str> {
    if ops.is_empty() {
        out.push_str(part);
        part.clear();
        return Ok(());
    }
    parts.push(core::mem::take(part));
    if parts.iter().any(|p| p.trim().is_empty()) {
        return Err("invalid bitwise expression");
    }
    let mut opens = alloc::vec![0u8; parts.len()];
    let mut closes = alloc::vec![0u8; parts.len()];
    let mut i = 0;
    while i < ops.len() {
        if ops[i] == '&' {
            let start = i;
            while i < ops.len() && ops[i] == '&' {
                i += 1;
            }
            opens[start] += 1;
            closes[i] += 1;
        } else {
            i += 1;
        }
    }
    i = 0;
    while i < ops.len() {
        let start = i;
        let mut has_xor = false;
        while i < ops.len() && ops[i] != '|' {
            has_xor |= ops[i] == '^';
            i += 1;
        }
        if has_xor {
            opens[start] += 1;
            closes[i] += 1;
        }
        if i < ops.len() {
            i += 1;
        }
    }
    for (i, value) in parts.drain(..).enumerate() {
        for _ in 0..opens[i] {
            out.push('(');
        }
        out.push('(');
        out.push_str(&value);
        out.push(')');
        for _ in 0..closes[i] {
            out.push(')');
        }
        if let Some(op) = ops.get(i) {
            out.push(' ');
            out.push(*op);
            out.push(' ');
        }
    }
    ops.clear();
    Ok(())
}
