use crate::{
    lexer::skip_quoted,
    recursive_sets::{gap, skip_trivia, tokens},
};
use alloc::{borrow::Cow, string::String, vec::Vec};

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    if !sql
        .as_bytes()
        .windows(4)
        .any(|word| word.eq_ignore_ascii_case(b"WITH"))
        || !sql
            .as_bytes()
            .windows(6)
            .any(|word| word.eq_ignore_ascii_case(b"OFFSET"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    let chars: Vec<char> = sql.chars().collect();
    let words = tokens(&chars)?;
    let mut has_default = false;
    for (index, pair) in words.windows(2).enumerate() {
        if pair[0].word != "WITH" || pair[1].word != "OFFSET" || pair[0].depth != pair[1].depth {
            continue;
        }
        if !gap(&chars, &pair[0], &pair[1]) {
            continue;
        }
        let after = index + 2;
        let following = words.get(after).filter(|word| word.depth == pair[1].depth);
        let cursor = skip_trivia(&chars, pair[1].end)?;
        let punctuation = chars
            .get(cursor)
            .is_none_or(|c| matches!(c, ',' | ')' | ';'));
        let quoted_alias = |start: usize| -> Option<bool> {
            if chars.get(start) != Some(&'`') {
                return None;
            }
            let end = skip_quoted(&chars, start)?;
            Some(
                chars[start + 1..end - 1]
                    .iter()
                    .copied()
                    .map(|c| c.to_ascii_uppercase())
                    .eq("OFFSET".chars()),
            )
        };
        let explicit_quoted = following
            .filter(|word| word.word == "AS")
            .and_then(|word| skip_trivia(&chars, word.end).ok())
            .and_then(quoted_alias);
        let default_alias = quoted_alias(cursor).or(explicit_quoted).unwrap_or(
            punctuation
                || following.is_none_or(|word| {
                    [
                        "WHERE", "GROUP", "ORDER", "LIMIT", "JOIN", "LEFT", "RIGHT", "FULL",
                        "CROSS", "ON", "QUALIFY", "UNION", "HAVING",
                    ]
                    .contains(&word.word.as_str())
                        || word.word == "OFFSET"
                        || word.word == "AS"
                            && words.get(after + 1).is_some_and(|name| {
                                name.depth == word.depth && name.word == "OFFSET"
                            })
                }),
        );
        has_default |= default_alias;
    }
    if !has_default {
        return Ok(Cow::Borrowed(sql));
    }
    let mut out = String::with_capacity(sql.len());
    let mut last = 0;
    let mut limits = Vec::<bool>::new();
    for (index, word) in words.iter().enumerate() {
        limits.resize(limits.len().max(word.depth + 1), false);
        if matches!(
            word.word.as_str(),
            "SELECT" | "UNION" | "INTERSECT" | "EXCEPT"
        ) {
            limits[word.depth] = false;
        } else if word.word == "LIMIT" {
            limits[word.depth] = true;
        }
        if word.word != "OFFSET" || limits[word.depth] {
            continue;
        }
        if index > 0
            && words[index - 1].word == "WITH"
            && words[index - 1].depth == word.depth
            && gap(&chars, &words[index - 1], word)
        {
            continue;
        }
        let next = skip_trivia(&chars, word.end)?;
        if chars
            .get(next)
            .is_some_and(|c| *c == '(' || *c == '?' || *c == '@' || c.is_ascii_digit())
        {
            continue;
        }
        if let (Some(previous), Some(following)) = (
            index.checked_sub(1).and_then(|i| words.get(i)),
            words.get(index + 1),
        ) && previous.depth == word.depth
            && following.depth == word.depth
            && gap(&chars, word, following)
            && gap(&chars, previous, word)
            && ![
                "SELECT", "BY", "AND", "OR", "WHERE", "ON", "WHEN", "THEN", "ELSE", "AS",
            ]
            .contains(&previous.word.as_str())
            && ![
                "FROM", "WHERE", "GROUP", "ORDER", "LIMIT", "ASC", "DESC", "NULLS", "AS", "IS",
                "IN", "BETWEEN", "AND", "OR", "JOIN", "UNION", "QUALIFY", "HAVING",
            ]
            .contains(&following.word.as_str())
        {
            continue;
        }
        out.extend(chars[last..word.start].iter());
        out.push_str("`offset`");
        last = word.end;
    }
    if last == 0 {
        Ok(Cow::Borrowed(sql))
    } else {
        out.extend(chars[last..].iter());
        Ok(Cow::Owned(out))
    }
}
