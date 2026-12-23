use crate::{Error, Result, lex};

pub(super) struct Assertion {
    pub(super) sql: String,
    pub(super) expression: String,
    pub(super) parameter: Option<String>,
    pub(super) positional_index: Option<usize>,
}

pub(super) fn parse(sql: &str) -> Result<Option<Assertion>> {
    if !sql
        .as_bytes()
        .windows(20)
        .any(|w| w.eq_ignore_ascii_case(b"ASSERT_ROWS_MODIFIED"))
        || !googlesql::is_dml(sql)
    {
        return Ok(None);
    }
    let tokens = lex::tokens(sql, true);
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            _ if depth == 0 && token.text.eq_ignore_ascii_case("ASSERT_ROWS_MODIFIED") => {
                let tail = &tokens[index + 1..];
                let end = tail
                    .iter()
                    .position(|t| {
                        !t.quoted && (t.text == ";" || t.text.eq_ignore_ascii_case("THEN"))
                    })
                    .unwrap_or(tail.len());
                let expression = &tail[..end];
                let scalar = match expression {
                    [cast, open, inner @ .., as_token, kind, close]
                        if cast.text.eq_ignore_ascii_case("CAST")
                            && open.text == "("
                            && as_token.text.eq_ignore_ascii_case("AS")
                            && kind.text.eq_ignore_ascii_case("INT64")
                            && close.text == ")" =>
                    {
                        inner
                    }
                    _ => expression,
                };
                let valid = match scalar {
                    [value] => {
                        !value.quoted
                            && (value.text.eq_ignore_ascii_case("NULL")
                                || value.text == "?"
                                || value.text.bytes().all(|c| c.is_ascii_digit()))
                    }
                    [sign, value] => {
                        !sign.quoted
                            && !value.quoted
                            && ((matches!(sign.text.as_str(), "-" | "+")
                                && value.text.bytes().all(|c| c.is_ascii_digit()))
                                || (sign.text == "@"
                                    && value
                                        .text
                                        .bytes()
                                        .all(|c| c.is_ascii_alphanumeric() || c == b'_')))
                    }
                    _ => false,
                };
                if !valid {
                    return Err(Error::InvalidQuery(
                        "ASSERT_ROWS_MODIFIED requires an INT64 literal or parameter".into(),
                    ));
                }
                if scalar.first().is_some_and(|t| t.text == "?")
                    && tail[end..].iter().any(|t| !t.quoted && t.text == "?")
                {
                    return Err(Error::InvalidQuery(
                        "Positional parameters after ASSERT_ROWS_MODIFIED are unsupported".into(),
                    ));
                }
                let end = tail.get(end).map_or(sql.len(), |t| t.start);
                return Ok(Some(Assertion {
                    sql: format!("{} {}", &sql[..token.start], &sql[end..]),
                    expression: sql[token.end..end].trim().to_owned(),
                    parameter: match (expression, scalar) {
                        ([..], [sigil, name]) if expression.len() == 2 && sigil.text == "@" => {
                            Some(name.text.clone())
                        }
                        _ => None,
                    },
                    positional_index: scalar.first().filter(|t| t.text == "?").map(|_| {
                        tokens[..index]
                            .iter()
                            .filter(|t| !t.quoted && t.text == "?")
                            .count()
                    }),
                }));
            }
            _ => {}
        }
    }
    Ok(None)
}
