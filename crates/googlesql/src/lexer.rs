use alloc::{string::String, vec::Vec};

pub(super) fn skip_comment(chars: &[char], start: usize) -> Result<Option<usize>, &'static str> {
    let Some(&c) = chars.get(start) else {
        return Ok(None);
    };
    if c == '#' || c == '-' && chars.get(start + 1) == Some(&'-') {
        let mut end = start + 1;
        while end < chars.len() && chars[end] != '\n' {
            if end.is_multiple_of(1024) {
                crate::cancellation::check()?;
            }
            end += 1;
        }
        Ok(Some(end))
    } else if c == '/' && chars.get(start + 1) == Some(&'*') {
        let mut end = start + 2;
        while end + 1 < chars.len() && !(chars[end] == '*' && chars[end + 1] == '/') {
            if end.is_multiple_of(1024) {
                crate::cancellation::check()?;
            }
            end += 1;
        }
        if end + 1 >= chars.len() {
            return Err("unterminated comment");
        }
        Ok(Some(end + 2))
    } else {
        Ok(None)
    }
}

pub(super) fn skip_quoted(chars: &[char], start: usize) -> Option<usize> {
    let quote = chars[start];
    let mut i = start + 1;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
        } else if chars[i] == quote {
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

pub(super) fn subscript_content(chars: &[char], open: usize) -> Option<(String, usize)> {
    let mut depth = 1;
    let mut i = open + 1;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '\'' | '"' | '`') {
            i = skip_quoted(chars, i).unwrap_or(chars.len());
            continue;
        } else if c == '[' {
            depth += 1;
        } else if c == ']' {
            depth -= 1;
            if depth == 0 {
                return Some((chars[open + 1..i].iter().collect(), i + 1));
            }
        }
        i += 1;
    }
    None
}

pub(super) fn function_args(
    chars: &[char],
    open: usize,
) -> Result<(Vec<String>, usize), &'static str> {
    let closing = if chars.get(open) == Some(&'[') {
        ']'
    } else {
        ')'
    };
    let mut args = Vec::new();
    let mut start = open + 1;
    let mut i = start;
    let mut depth = 0usize;
    let mut type_depth = 0usize;
    let mut next_cancel_check = i;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        let c = chars[i];
        if matches!(c, '\'' | '"' | '`') {
            i = skip_quoted(chars, i).unwrap_or(chars.len());
            continue;
        } else if let Some(end) = skip_comment(chars, i)? {
            i = end;
            continue;
        } else if c == '<' {
            let mut end = i;
            while end > start && chars[end - 1].is_whitespace() {
                end -= 1;
            }
            let mut word = end;
            while word > start
                && (chars[word - 1].is_ascii_alphanumeric() || chars[word - 1] == '_')
            {
                word -= 1;
            }
            let name: String = chars[word..end].iter().collect();
            if type_depth > 0
                || ["STRUCT", "ARRAY", "RANGE", "MAP"]
                    .iter()
                    .any(|kind| name.eq_ignore_ascii_case(kind))
            {
                type_depth += 1;
            }
        } else if c == '>' && type_depth > 0 {
            type_depth -= 1;
        } else if c == '(' || c == '[' {
            depth += 1;
        } else if c == closing && depth == 0 {
            let value: String = chars[start..i].iter().collect();
            if !value.trim().is_empty() {
                args.push(value);
            }
            return Ok((args, i + 1));
        } else if c == ')' || c == ']' {
            depth = depth.saturating_sub(1);
        } else if c == ',' && depth == 0 && type_depth == 0 {
            args.push(chars[start..i].iter().collect());
            start = i + 1;
        }
        i += 1;
    }
    Err("unterminated function call")
}

pub(super) fn parenthesis_end(chars: &[char], open: usize) -> Result<usize, &'static str> {
    parenthesis_end_with(chars, open, skip_quoted)
}

pub(super) fn parenthesis_end_with(
    chars: &[char],
    open: usize,
    quoted: impl Fn(&[char], usize) -> Option<usize>,
) -> Result<usize, &'static str> {
    let mut level = 1usize;
    let mut i = open + 1;
    let mut check = i;
    while i < chars.len() {
        if i >= check {
            crate::cancellation::check()?;
            check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = quoted(chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = skip_comment(chars, i)? {
            i = end;
        } else {
            if chars[i] == '(' {
                level += 1;
            }
            if chars[i] == ')' {
                level -= 1;
                if level == 0 {
                    return Ok(i + 1);
                }
            }
            i += 1;
        }
    }
    Err("unclosed parenthesis")
}

pub(super) fn word_end(chars: &[char], start: usize) -> usize {
    let mut end = start + 1;
    while chars
        .get(end)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    {
        end += 1;
    }
    end
}

pub(super) fn identifier(value: &str) -> bool {
    let mut chars = value.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn split_list(value: &str) -> Result<Vec<String>, &'static str> {
    let mut chars = Vec::with_capacity(value.len() + 2);
    chars.push('(');
    chars.extend(value.chars());
    chars.push(')');
    function_args(&chars, 0).map(|(items, _)| items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn list_splitting_preserves_nested_types_quotes_and_comments() {
        assert_eq!(
            split_list("STRUCT<a INT64, b ARRAY<STRING>>(1, ['x,y']), /* , */ `a,b`, f(1, 2)")
                .unwrap(),
            vec![
                "STRUCT<a INT64, b ARRAY<STRING>>(1, ['x,y'])",
                " /* , */ `a,b`",
                " f(1, 2)"
            ]
        );
        assert!(split_list("1, /* unterminated").is_err());
    }
}
