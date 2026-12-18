use crate::lex;

pub(super) fn rewrite(sql: &str) -> Option<String> {
    if !sql
        .as_bytes()
        .windows(4)
        .any(|w| w.eq_ignore_ascii_case(b"FROM"))
    {
        return None;
    }
    let tokens = lex::tokens(sql, false);
    let is = |i: usize, word: &str| {
        tokens
            .get(i)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
    };
    if !is(0, "UPDATE") {
        return None;
    }
    let mut depth = 0usize;
    let mut set = None;
    let mut from = None;
    let mut where_index = None;
    let mut end = tokens.len();
    for (i, token) in tokens.iter().enumerate().skip(1) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.checked_sub(1)?,
            ";" if depth == 0 => {
                if i + 1 != tokens.len() {
                    return None;
                }
                end = i;
                break;
            }
            _ if depth == 0 && is(i, "SET") && set.is_none() => set = Some(i),
            _ if depth == 0
                && is(i, "FROM")
                && !is(i.saturating_sub(1), "DISTINCT")
                && from.is_none()
                && set.is_some() =>
            {
                from = Some(i)
            }
            _ if depth == 0 && is(i, "WHERE") && from.is_some() => {
                where_index = Some(i);
                break;
            }
            _ => {}
        }
    }
    let (set, from, where_index) = (set?, from?, where_index?);
    if set <= 1 || from <= set + 1 || where_index <= from + 1 {
        return None;
    }
    // Only a single table and optional alias; complex FROM scopes require their own translation.
    if tokens[from + 1..where_index]
        .iter()
        .any(|t| !t.quoted && matches!(t.text.as_str(), "," | "(" | ")"))
        || (from + 1..where_index).any(|i| is(i, "JOIN") || is(i, "SELECT") || is(i, "UNNEST"))
    {
        return None;
    }
    for (i, token) in tokens.iter().enumerate().skip(where_index + 1) {
        if !token.quoted && (token.text == ";" || is(i, "RETURNING")) {
            if token.text == ";" && i + 1 == tokens.len() {
                end = i;
                break;
            }
            return None;
        }
    }
    if end <= where_index + 1 {
        return None;
    }
    let end_offset = tokens.get(end).map_or(sql.len(), |t| t.start);
    let render = |start: usize, end: usize| {
        let mut output = String::new();
        let mut cursor = start;
        let mut index = 0usize;
        for token in &tokens {
            if !token.quoted && token.text == "?" {
                index += 1;
                if token.start >= start && token.end <= end {
                    output.push_str(&sql[cursor..token.start]);
                    output.push_str(&format!("${index}"));
                    cursor = token.end;
                }
            }
        }
        output.push_str(&sql[cursor..end]);
        output.trim().to_owned()
    };
    Some(format!(
        "MERGE INTO {}\nUSING {}\nON ({}\n) WHEN MATCHED THEN UPDATE SET {}\n",
        render(tokens[0].end, tokens[set].start),
        render(tokens[from].end, tokens[where_index].start),
        render(tokens[where_index].end, end_offset),
        render(tokens[set].end, tokens[from].start)
    ))
}
