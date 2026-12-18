use crate::{QueryCancellation, Result, lex};
use duckdb::Connection;

fn simple_table_query(sql: &str) -> bool {
    let tokens = lex::tokens(sql, false);
    let Some(from) = tokens
        .iter()
        .position(|t| !t.quoted && t.text.eq_ignore_ascii_case("FROM"))
    else {
        return false;
    };
    let Some(order) = tokens
        .iter()
        .position(|t| !t.quoted && t.text.eq_ignore_ascii_case("ORDER"))
    else {
        return false;
    };
    if from < 2 || order <= from + 3 {
        return false;
    }
    let projection = &tokens[1..from];
    if projection.iter().enumerate().any(|(i, t)| {
        if i.is_multiple_of(2) {
            !t.quoted
                && !t
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        } else {
            t.text != ","
        }
    }) || projection.len().is_multiple_of(2)
    {
        return false;
    }
    let source = &tokens[from + 1..order];
    if source.len() < 3
        || !source[0].quoted
        || !source[0].text.starts_with("bq_")
        || source[1].text != "."
        || !source[2].quoted
    {
        return false;
    }
    match &source[3..] {
        [] => true,
        [alias] => {
            alias.quoted
                || alias
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        }
        [as_word, alias] => {
            !as_word.quoted
                && as_word.text.eq_ignore_ascii_case("AS")
                && (alias.quoted
                    || alias
                        .text
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_'))
        }
        _ => false,
    }
}

pub(super) fn rewrite(
    db: &Connection,
    sql: &str,
    cancellation: Option<&QueryCancellation>,
) -> Result<Option<String>> {
    let contains = |word: &[u8]| {
        sql.as_bytes()
            .windows(word.len())
            .any(|part| part.eq_ignore_ascii_case(word))
    };
    if !contains(b"ARRAY") || !contains(b"ORDER") {
        return Ok(None);
    }
    if let Some(control) = cancellation {
        control.check()?;
    }
    let tokens = lex::tokens(sql, false);
    let mut edits = Vec::new();
    let mut i = 0;
    while i + 2 < tokens.len() {
        if tokens[i].quoted
            || !tokens[i].text.eq_ignore_ascii_case("ARRAY")
            || tokens[i + 1].text != "("
            || !tokens[i + 2].text.eq_ignore_ascii_case("SELECT")
        {
            i += 1;
            continue;
        }
        let mut level = 1usize;
        let mut close = i + 2;
        while close < tokens.len() && level > 0 {
            if !tokens[close].quoted {
                match tokens[close].text.as_str() {
                    "(" => level += 1,
                    ")" => level -= 1,
                    _ => {}
                }
            }
            close += 1;
        }
        if level != 0 {
            break;
        }
        let start = tokens[i + 2].start;
        let end = tokens[close - 1].start;
        let inner = &sql[start..end];
        if !inner.contains('?')
            && simple_table_query(inner)
            && inner
                .as_bytes()
                .windows(5)
                .any(|part| part.eq_ignore_ascii_case(b"ORDER"))
        {
            if let Some(control) = cancellation {
                control.check()?;
            }
            let prepared = db.prepare(&format!("SELECT * FROM ({inner}\n) LIMIT 0"));
            if let Some(control) = cancellation {
                control.check()?;
            }
            if let Ok(mut stmt) = prepared {
                let result = stmt.query([]);
                if result.is_ok() {
                    drop(result);
                    if let Some(order) = lex::bignumeric_order(inner, &stmt) {
                        edits.push((start, end, order));
                    }
                }
                if let Some(control) = cancellation {
                    control.check()?;
                }
            }
        }
        i = close;
    }
    if edits.is_empty() {
        return Ok(None);
    }
    let mut result = sql.to_owned();
    for (start, end, replacement) in edits.into_iter().rev() {
        result.replace_range(start..end, &replacement);
    }
    Ok(Some(result))
}
