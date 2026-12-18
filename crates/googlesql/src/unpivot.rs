use crate::{
    lexer::function_args,
    recursive_sets::{skip_trivia, tokens},
};
use alloc::{borrow::Cow, format, string::String, vec::Vec};

fn identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    rewrite_nested(sql, 0)
}

fn rewrite_nested(sql: &str, depth: usize) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(7)
        .any(|w| w.eq_ignore_ascii_case(b"UNPIVOT"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let words = tokens(&chars)?;
    let mut edits = Vec::new();
    let mut previous = Vec::<Option<usize>>::new();
    let mut second = Vec::<Option<usize>>::new();
    for (index, word) in words.iter().enumerate() {
        if index % 1024 == 0 {
            crate::cancellation::check()?;
        }
        previous.truncate(word.depth + 1);
        second.truncate(word.depth + 1);
        previous.resize(previous.len().max(word.depth + 1), None);
        second.resize(second.len().max(word.depth + 1), None);
        let prior = previous[word.depth];
        let earlier = second[word.depth];
        second[word.depth] = prior;
        previous[word.depth] = Some(index);
        if word.word != "UNPIVOT" {
            continue;
        }
        let Some(from) = prior.map(|i| &words[i]) else {
            continue;
        };
        let from = if from.word == "FROM" {
            from
        } else if let Some(from) = earlier.map(|i| &words[i]).filter(|w| w.word == "FROM") {
            from
        } else {
            continue;
        };
        let name: String = chars[from.end..word.start].iter().collect();
        let relation_start = skip_trivia(&chars, from.end)?;
        let derived = chars.get(relation_start) == Some(&'(')
            && function_args(&chars, relation_start)
                .ok()
                .and_then(|(_, end)| skip_trivia(&chars, end).ok())
                == Some(word.start);
        if !derived && !identifier(name.trim()) {
            continue;
        }
        let mut pos = skip_trivia(&chars, word.end)?;
        let mut include_nulls = false;
        for (modifier, include) in [("INCLUDE", true), ("EXCLUDE", false)] {
            let end = pos + modifier.len();
            if chars.get(pos..end).is_some_and(|v| {
                v.iter()
                    .copied()
                    .map(|c| c.to_ascii_uppercase())
                    .eq(modifier.chars())
            }) {
                pos = skip_trivia(&chars, end)?;
                let end = pos + 5;
                if !chars.get(pos..end).is_some_and(|v| {
                    v.iter()
                        .copied()
                        .map(|c| c.to_ascii_uppercase())
                        .eq("NULLS".chars())
                }) {
                    return Err("invalid UNPIVOT null modifier");
                }
                include_nulls = include;
                pos = skip_trivia(&chars, end)?;
                break;
            }
        }
        if chars.get(pos) != Some(&'(') {
            continue;
        }
        let (args, end) = function_args(&chars, pos)?;
        if args.len() != 1 {
            continue;
        }
        let body = &args[0];
        let inner: Vec<char> = body.chars().collect();
        let tokens = tokens(&inner)?;
        let Some(for_token) = tokens.iter().find(|t| t.depth == 0 && t.word == "FOR") else {
            continue;
        };
        let Some(in_token) = tokens
            .iter()
            .find(|t| t.depth == 0 && t.word == "IN" && t.start > for_token.end)
        else {
            continue;
        };
        let raw_values: String = inner[..for_token.start].iter().collect();
        let raw_label: String = inner[for_token.end..in_token.start].iter().collect();
        let label = raw_label.trim();
        if !identifier(label) {
            continue;
        }
        let values = raw_values.trim();
        let values = if values.starts_with('(') && values.ends_with(')') {
            &values[1..values.len() - 1]
        } else {
            values
        };
        let values: Vec<&str> = values.split(',').map(str::trim).collect();
        if values.is_empty() || values.iter().any(|s| !identifier(s)) {
            continue;
        }
        let names = values.join(", ");
        let all = format!("{names}, {label}");
        let filter = if include_nulls {
            String::new()
        } else {
            format!(
                " WHERE {}",
                values
                    .iter()
                    .map(|v| format!("{v} IS NOT NULL"))
                    .collect::<Vec<_>>()
                    .join(" OR ")
            )
        };
        let table = name.trim();
        let table = if derived {
            if depth >= 16 {
                return Err("UNPIVOT nesting too deep");
            }
            rewrite_nested(table, depth + 1)?
        } else {
            Cow::Borrowed(table)
        };
        let replacement = format!(
            "(SELECT * EXCLUDE ({all}), {all} FROM {table} UNPIVOT INCLUDE NULLS ({body}){filter})"
        );
        edits.push((from.end, end, replacement));
    }
    if edits.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    edits.sort_by_key(|edit| edit.0);
    let mut out = String::new();
    let mut last = 0;
    for (start, end, replacement) in edits {
        if start < last {
            continue;
        }
        out.extend(chars[last..start].iter());
        out.push(' ');
        out.push_str(&replacement);
        last = end;
    }
    out.extend(chars[last..].iter());
    Ok(Cow::Owned(out))
}
