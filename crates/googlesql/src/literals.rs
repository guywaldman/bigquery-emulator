use alloc::{format, string::String, vec::Vec};

pub(super) fn type_numbers(sql: &str) -> Result<(String, bool), &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut positional = 0usize;
    let mut named = false;
    let mut last_word = String::new();
    let mut type_depth = Vec::new();
    let mut order_stack = Vec::new();
    let mut order_by = false;
    while i < chars.len() {
        if let Some(end) = super::skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        let c = chars[i];
        if matches!(c, '\'' | '"' | '`') {
            let end =
                super::skip_quoted(&chars, i).ok_or("unterminated quoted string or identifier")?;
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if c == '?' {
            out.push_str(&format!("@__bq_positional_{positional}"));
            positional += 1;
            i += 1;
            last_word.clear();
            continue;
        }
        if c == '@' {
            named = true;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let upper = word.to_ascii_uppercase();
            if upper == "BY" && matches!(last_word.as_str(), "ORDER" | "GROUP") {
                order_by = true;
            }
            if matches!(
                upper.as_str(),
                "LIMIT" | "OFFSET" | "HAVING" | "QUALIFY" | "UNION" | "SELECT" | "FROM" | "WHERE"
            ) {
                order_by = false;
            }
            last_word = upper;
            out.push_str(&word);
            continue;
        }
        if c == '(' {
            type_depth.push(
                matches!(
                    last_word.as_str(),
                    "NUMERIC"
                        | "DECIMAL"
                        | "BIGNUMERIC"
                        | "BIGDECIMAL"
                        | "STRING"
                        | "BYTES"
                        | "TIMESTAMP"
                ) || type_depth.last().copied().unwrap_or(false),
            );
            order_stack.push(order_by);
            order_by = false;
            last_word.clear();
        } else if c == ')' {
            type_depth.pop();
            order_by = order_stack.pop().unwrap_or(false);
            last_word.clear();
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            i += 1;
            while chars.get(i).is_some_and(char::is_ascii_digit) {
                i += 1;
            }
            let mut float = c == '.';
            if c != '.' && chars.get(i) == Some(&'.') {
                float = true;
                i += 1;
                while chars.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
            }
            if matches!(chars.get(i), Some('e' | 'E')) {
                float = true;
                i += 1;
                if matches!(chars.get(i), Some('+' | '-')) {
                    i += 1;
                }
                while chars.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
            }
            let literal: String = chars[start..i].iter().collect();
            if matches!(last_word.as_str(), "INTERVAL" | "LIMIT" | "OFFSET" | "DATE")
                || type_depth.last().copied().unwrap_or(false)
                || order_by
                || (!float && literal.parse::<i64>().is_err())
                || chars
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
            {
                out.push_str(&literal);
            } else {
                out.push_str(&format!(
                    "CAST({literal} AS {})",
                    if float { "DOUBLE" } else { "BIGINT" }
                ));
            }
            last_word.clear();
            continue;
        }
        if !c.is_whitespace() && c != '-' && c != '+' {
            last_word.clear();
        }
        out.push(c);
        i += 1;
    }
    if positional > 0 && named {
        return Err("cannot mix named and positional parameters");
    }
    Ok((out, positional > 0))
}
