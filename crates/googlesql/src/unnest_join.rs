use crate::recursive_sets::{gap, skip_trivia, tokens};
use alloc::{borrow::Cow, string::String, vec::Vec};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(6)
        .any(|w| w.eq_ignore_ascii_case(b"UNNEST"))
        || !sql
            .as_bytes()
            .windows(4)
            .any(|w| w.eq_ignore_ascii_case(b"JOIN"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let words = tokens(&chars)?;
    let mut insertions = Vec::new();
    for (i, pair) in words.windows(2).enumerate() {
        if pair[0].word != "JOIN"
            || pair[1].word != "UNNEST"
            || pair[0].depth != pair[1].depth
            || !gap(&chars, &pair[0], &pair[1])
        {
            continue;
        }
        if i > 0
            && words[i - 1].depth == pair[0].depth
            && words[i - 1].word == "CROSS"
            && gap(&chars, &words[i - 1], &pair[0])
        {
            continue;
        }
        let open = skip_trivia(&chars, pair[1].end)?;
        if chars.get(open) != Some(&'(') {
            continue;
        }
        let mut end = crate::lexer::parenthesis_end(&chars, open)?;
        let mut cursor = skip_trivia(&chars, end)?;
        if let Some((name, next)) = identifier(&chars, cursor) {
            if name.eq_ignore_ascii_case("AS") {
                cursor = skip_trivia(&chars, next)?;
                let Some((_, next)) = identifier(&chars, cursor) else {
                    continue;
                };
                end = next;
            } else if !reserved(&name) {
                end = next;
            }
        }
        cursor = skip_trivia(&chars, end)?;
        if let Some((name, next)) = identifier(&chars, cursor)
            && name.eq_ignore_ascii_case("WITH")
        {
            let offset_start = skip_trivia(&chars, next)?;
            let Some((offset, next)) = identifier(&chars, offset_start) else {
                continue;
            };
            if !offset.eq_ignore_ascii_case("OFFSET") {
                continue;
            }
            end = next;
            cursor = skip_trivia(&chars, end)?;
            if let Some((name, next)) = identifier(&chars, cursor) {
                if name.eq_ignore_ascii_case("AS") {
                    cursor = skip_trivia(&chars, next)?;
                    let Some((_, next)) = identifier(&chars, cursor) else {
                        continue;
                    };
                    end = next;
                } else if !reserved(&name) {
                    end = next;
                }
            }
        }
        cursor = skip_trivia(&chars, end)?;
        if let Some((name, _)) = identifier(&chars, cursor) {
            if name.eq_ignore_ascii_case("ON") || name.eq_ignore_ascii_case("USING") {
                continue;
            }
            if !reserved(&name) {
                continue;
            }
        } else if chars
            .get(cursor)
            .is_some_and(|c| !matches!(c, ',' | ')' | ';'))
        {
            continue;
        }
        insertions.push(end);
    }
    if insertions.is_empty() {
        return Ok(Cow::Borrowed(sql));
    }
    let mut result = String::with_capacity(sql.len() + insertions.len() * 8);
    let mut last = 0;
    for end in insertions {
        result.extend(chars[last..end].iter());
        result.push_str(" ON TRUE");
        last = end;
    }
    result.extend(chars[last..].iter());
    Ok(Cow::Owned(result))
}

fn identifier(chars: &[char], start: usize) -> Option<(String, usize)> {
    if chars.get(start) == Some(&'`') {
        let end = crate::skip_quoted(chars, start)?;
        return Some((chars[start..end].iter().collect(), end));
    }
    if !chars
        .get(start)
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
    {
        return None;
    }
    let mut end = start + 1;
    while chars
        .get(end)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    {
        end += 1;
    }
    Some((chars[start..end].iter().collect(), end))
}

fn reserved(name: &str) -> bool {
    [
        "WITH",
        "ON",
        "USING",
        "WHERE",
        "GROUP",
        "HAVING",
        "QUALIFY",
        "WINDOW",
        "ORDER",
        "LIMIT",
        "UNION",
        "INTERSECT",
        "EXCEPT",
        "JOIN",
        "INNER",
        "LEFT",
        "RIGHT",
        "FULL",
        "CROSS",
    ]
    .iter()
    .any(|word| name.eq_ignore_ascii_case(word))
}
