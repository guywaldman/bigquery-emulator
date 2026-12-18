use crate::{simple_operand_start, skip_comment, skip_quoted};
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(crate) fn rewrite(sql: String) -> Result<String, &'static str> {
    if !sql.bytes().any(|c| matches!(c, b'=' | b'<' | b'>')) {
        return Ok(sql);
    }
    let first = crate::first_keyword(&sql);
    if !first.eq_ignore_ascii_case("SELECT") && !first.eq_ignore_ascii_case("WITH") {
        return Ok(sql);
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).unwrap_or(chars.len());
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        let (op, width, negate) = match (c, chars.get(i + 1)) {
            ('!', Some('=')) | ('<', Some('>')) => ("eq", 2, true),
            ('<', Some('=')) => ("le", 2, false),
            ('>', Some('=')) => ("ge", 2, false),
            ('=', _) if !out.ends_with(':') => ("eq", 1, false),
            ('<', Some('<')) | ('>', Some('>')) => {
                out.push(c);
                out.push(c);
                i += 2;
                continue;
            }
            ('<', _) => ("lt", 1, false),
            ('>', _) => ("gt", 1, false),
            _ => {
                out.push(c);
                i += 1;
                continue;
            }
        };
        let left = out.trim_end();
        let Some(mut start) =
            simple_operand_start(left).or_else(|| left.ends_with('?').then(|| left.len() - 1))
        else {
            out.push(c);
            i += 1;
            continue;
        };
        while start > 0 && left.as_bytes()[start - 1] == b'.' {
            let prefix = &left[..start - 1];
            let Some(previous) = simple_operand_start(prefix) else {
                break;
            };
            start = previous;
        }
        if left[..start]
            .trim_end()
            .get(left[..start].trim_end().len().saturating_sub(4)..)
            .is_some_and(|s| s.eq_ignore_ascii_case("JSON"))
        {
            let prefix = left[..start].trim_end();
            let pos = prefix.len() - 4;
            if pos == 0 || !prefix.as_bytes()[pos - 1].is_ascii_alphanumeric() {
                start = pos;
            }
        }
        let mut right = i + width;
        while chars.get(right).is_some_and(|c| c.is_whitespace()) {
            right += 1;
        }
        let Some(end) = operand_end(&chars, right) else {
            out.push(c);
            i += 1;
            continue;
        };
        let mut end = end;
        if chars[right..end]
            .iter()
            .collect::<String>()
            .eq_ignore_ascii_case("JSON")
        {
            let mut next = end;
            while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                next += 1;
            }
            if matches!(chars.get(next), Some('\'') | Some('"')) {
                end = skip_quoted(&chars, next).unwrap_or(chars.len());
            }
        }
        if left[..start]
            .trim_end()
            .ends_with(['+', '-', '*', '/', '%', '.'])
            || chars.get(end..).is_some_and(|tail| {
                tail.iter()
                    .find(|c| !c.is_whitespace())
                    .is_some_and(|c| matches!(c, '+' | '-' | '*' | '/' | '%'))
            })
        {
            out.extend(chars[i..i + width].iter());
            i += width;
            continue;
        }
        let lhs = left[start..].to_string();
        let rhs: String = chars[right..end].iter().collect();
        let structured = lhs
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("JSON "))
            || rhs
                .get(..5)
                .is_some_and(|s| s.eq_ignore_ascii_case("JSON "))
            || lhs
                .get(..12)
                .is_some_and(|s| s.eq_ignore_ascii_case("struct_pack("))
            || rhs
                .get(..12)
                .is_some_and(|s| s.eq_ignore_ascii_case("struct_pack("));
        let literal = |s: &str| {
            s.starts_with(['\'', '"'])
                || s.trim_start_matches(['+', '-'])
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
                || ["NULL", "TRUE", "FALSE"]
                    .iter()
                    .any(|v| s.eq_ignore_ascii_case(v))
        };
        let parameter = lhs.starts_with('@') || lhs == "?" || rhs.starts_with('@') || rhs == "?";
        let left_prefix = left[..start]
            .trim_end()
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");
        if keyword(&rhs)
            || lhs.eq_ignore_ascii_case("END")
            || (lhs.starts_with(['\'', '"']) && keyword(left_prefix))
            || (!structured && !parameter && (literal(&lhs) || literal(&rhs)))
        {
            out.extend(chars[i..i + width].iter());
            i += width;
            continue;
        }
        out.truncate(start);
        out.push_str(&format!(
            "{}bq_internal.`{op}`({lhs}, {rhs})",
            if negate { "NOT " } else { "" }
        ));
        i = end;
    }
    Ok(out)
}

fn operand_end(chars: &[char], start: usize) -> Option<usize> {
    let c = *chars.get(start)?;
    if matches!(c, '\'' | '"') {
        return skip_quoted(chars, start);
    }
    let mut i = if c == '`' {
        skip_quoted(chars, start)?
    } else {
        start
    };
    if c == '-' || c == '+' {
        i += 1;
    }
    loop {
        match chars.get(i) {
            Some(c) if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '@' | '?') => i += 1,
            Some('`') if i > start && chars[i - 1] == '.' => i = skip_quoted(chars, i)?,
            _ => break,
        }
    }
    if i == start {
        return None;
    }
    if chars.get(i) == Some(&'(') {
        let mut depth = 1;
        i += 1;
        while i < chars.len() {
            if matches!(chars[i], '\'' | '"' | '`') {
                i = skip_quoted(chars, i)?;
                continue;
            }
            if chars[i] == '(' {
                depth += 1;
            }
            if chars[i] == ')' {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            i += 1;
        }
        return None;
    }
    Some(i)
}

fn keyword(word: &str) -> bool {
    [
        "CASE",
        "DATE",
        "DATETIME",
        "TIME",
        "TIMESTAMP",
        "TIMESTAMPTZ",
        "INTERVAL",
    ]
    .iter()
    .any(|keyword| word.eq_ignore_ascii_case(keyword))
}
