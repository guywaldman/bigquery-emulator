use crate::{Error, lex};
use serde_json::Value;

pub(super) struct Offset {
    frame: String,
    direction: String,
    value: String,
}

fn negative_offsets(sql: &str, config: &Value) -> Vec<Offset> {
    let tokens = lex::tokens(sql, true);
    let mut result = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        if token.quoted
            || !["ROWS", "RANGE"]
                .iter()
                .any(|s| token.text.eq_ignore_ascii_case(s))
            || !tokens
                .get(i + 1)
                .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("BETWEEN"))
        {
            continue;
        }
        let mut depth = 0usize;
        for j in i + 2..tokens.len() {
            let t = &tokens[j];
            if !t.quoted && t.text == "(" {
                depth += 1;
            }
            if !t.quoted && t.text == ")" {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            if depth != 0
                || t.quoted
                || !["PRECEDING", "FOLLOWING"]
                    .iter()
                    .any(|s| t.text.eq_ignore_ascii_case(s))
            {
                continue;
            }
            let marker = |index: usize| {
                tokens.get(index).is_some_and(|t| {
                    !t.quoted
                        && (t.text.eq_ignore_ascii_case("BETWEEN")
                            || t.text.eq_ignore_ascii_case("AND"))
                })
            };
            let mut is_null = j >= 2
                && marker(j - 2)
                && !tokens[j - 1].quoted
                && tokens[j - 1].text.eq_ignore_ascii_case("NULL");
            let value = if j >= 3
                && marker(j - 3)
                && tokens[j - 2].text == "-"
                && tokens[j - 1].text.bytes().all(|c| c.is_ascii_digit())
            {
                Some(format!("-{}", tokens[j - 1].text))
            } else {
                let parameter = if j >= 3 && marker(j - 3) && tokens[j - 2].text == "@" {
                    config["queryParameters"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|p| p["name"].as_str() == Some(tokens[j - 1].text.as_str()))
                } else if j >= 2 && marker(j - 2) && tokens[j - 1].text == "?" {
                    let index = tokens[..j - 1]
                        .iter()
                        .filter(|t| !t.quoted && t.text == "?")
                        .count();
                    config["queryParameters"].get(index)
                } else {
                    None
                };
                parameter.and_then(|p| {
                    let typ = p["parameterType"]["type"].as_str()?;
                    if ![
                        "INT64",
                        "INTEGER",
                        "FLOAT64",
                        "FLOAT",
                        "NUMERIC",
                        "BIGNUMERIC",
                    ]
                    .contains(&typ)
                    {
                        return None;
                    }
                    let v = &p["parameterValue"]["value"];
                    is_null = v.is_null();
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_number().map(ToString::to_string))
                })
            };
            if let Some(value) = value
                .filter(|v| v.parse::<f64>().is_ok_and(|n| n.is_finite() && n < 0.0))
                .or_else(|| is_null.then(String::new))
            {
                result.push(Offset {
                    frame: token.text.to_ascii_uppercase(),
                    direction: t.text.to_ascii_uppercase(),
                    value,
                });
            }
        }
    }
    result
}

pub(super) fn error(error: &duckdb::Error, sql: &str, config: &Value) -> Option<Error> {
    let text = error.to_string();
    let null_error = text
        .starts_with("Conversion Error: Could not convert string '__bq_null_window_offset__' to ")
        || text.starts_with(
            "Conversion Error: Could not convert string \"__bq_null_window_offset__\" to ",
        );
    if !null_error
        && !text.starts_with("Out of Range Error: Invalid RANGE ")
        && !text.starts_with("Invalid Input Error: Window ROWS ")
    {
        return None;
    }
    let offsets = negative_offsets(sql, config);
    if null_error
        && offsets
            .iter()
            .any(|offset| offset.frame == "RANGE" && offset.value.is_empty())
    {
        return Some(Error::InvalidQuery(
            "The boundary offset value cannot be null".into(),
        ));
    }
    let matches: Vec<_> = offsets
        .iter()
        .filter(|offset| {
            text.starts_with(&format!(
                "Out of Range Error: Invalid {} {} value",
                offset.frame, offset.direction
            )) || text.starts_with(&format!(
                "Invalid Input Error: Window {} {} expression cannot be negative",
                offset.frame, offset.direction
            ))
        })
        .collect();
    let [offset] = matches.as_slice() else {
        return None;
    };
    Some(Error::InvalidQuery(format!(
        "Window frame offset for PRECEDING or FOLLOWING must be non-negative, but was {}",
        offset.value
    )))
}
