use crate::lex;

pub(super) fn rewrite(sql: &str) -> crate::Result<Option<String>> {
    let tokens = lex::tokens(sql, false);
    let is = |i: usize, word: &str| {
        tokens
            .get(i)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
    };
    if !is(0, "UPDATE") {
        return Ok(None);
    }
    let mut depth = 0usize;
    let mut set = None;
    let mut from = None;
    for (i, token) in tokens.iter().enumerate().skip(1) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            _ if depth == 0 && is(i, "SET") && set.is_none() => set = Some(i),
            _ if depth == 0 && set.is_some() && is(i, "WHERE") => break,
            _ if depth == 0
                && set.is_some()
                && is(i, "FROM")
                && !is(i.saturating_sub(1), "DISTINCT") =>
            {
                from = Some(i);
                break;
            }
            _ => {}
        }
    }
    let Some(from) = from else {
        return Ok(None);
    };
    rewrite_inner(sql, &tokens, set.unwrap(), from)
        .map(Some)
        .ok_or_else(|| crate::Error::InvalidQuery("Unsupported UPDATE FROM source".into()))
}

fn rewrite_inner(sql: &str, tokens: &[lex::Token], set: usize, from: usize) -> Option<String> {
    let is = |i: usize, word: &str| {
        tokens
            .get(i)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
    };
    let mut depth = 0usize;
    let mut where_index = None;
    for (i, token) in tokens.iter().enumerate().skip(from + 1) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.checked_sub(1)?,
            _ if depth == 0 && is(i, "WHERE") => {
                where_index = Some(i);
                break;
            }
            _ => {}
        }
    }
    let where_index = where_index?;
    if set <= 1 || from <= set + 1 || where_index <= from + 1 {
        return None;
    }
    let mut end = tokens.len();
    let mut source_depth = 0usize;
    let mut source_commas = Vec::new();
    for token in &tokens[from + 1..where_index] {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => source_depth += 1,
            ")" | "]" => source_depth = source_depth.checked_sub(1)?,
            "," if source_depth == 0 => source_commas.push((token.start, token.end)),
            _ => {}
        }
    }
    if source_depth != 0 {
        return None;
    }
    let mut predicate_depth = 0usize;
    let mut returning = None;
    for (i, token) in tokens.iter().enumerate().skip(where_index + 1) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => predicate_depth += 1,
            ")" | "]" => predicate_depth = predicate_depth.checked_sub(1)?,
            ";" if predicate_depth == 0 => {
                if i + 1 != tokens.len() {
                    return None;
                }
                end = i;
                break;
            }
            _ if predicate_depth == 0 && is(i, "RETURNING") => {
                returning = Some(i);
                end = i;
                break;
            }
            _ => {}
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
        for token in tokens {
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
    let mut source = String::new();
    let mut cursor = tokens[from].end;
    for (start, end) in source_commas {
        source.push_str(&render(cursor, start));
        source.push_str(" CROSS JOIN ");
        cursor = end;
    }
    source.push_str(&render(cursor, tokens[where_index].start));
    Some(format!(
        "MERGE INTO {}\nUSING {}\nON ({}\n) WHEN MATCHED THEN UPDATE SET {}\n{}",
        render(tokens[0].end, tokens[set].start),
        source,
        render(tokens[where_index].end, end_offset),
        render(tokens[set].end, tokens[from].start),
        returning.map_or_else(String::new, |i| render(tokens[i].start, sql.len()))
    ))
}
