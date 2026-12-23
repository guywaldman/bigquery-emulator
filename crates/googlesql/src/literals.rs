use alloc::{format, string::String, vec::Vec};

fn decimal_cast_literal(chars: &[char], mut pos: usize) -> Option<(String, String, usize)> {
    while chars.get(pos).is_some_and(|c| c.is_whitespace()) {
        pos += 1;
    }
    if chars.get(pos) != Some(&'(') {
        return None;
    }
    pos += 1;
    while chars.get(pos).is_some_and(|c| c.is_whitespace()) {
        pos += 1;
    }
    let start = pos;
    while chars
        .get(pos)
        .is_some_and(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'))
    {
        pos += 1;
    }
    let value: String = chars[start..pos].iter().collect();
    if !value.contains(['.', 'e', 'E']) || !value.parse::<f64>().ok().is_some_and(f64::is_finite) {
        return None;
    }
    if !chars.get(pos).is_some_and(|c| c.is_whitespace()) {
        return None;
    }
    while chars.get(pos).is_some_and(|c| c.is_whitespace()) {
        pos += 1;
    }
    if !chars
        .get(pos..pos + 2)
        .is_some_and(|s| s[0].eq_ignore_ascii_case(&'A') && s[1].eq_ignore_ascii_case(&'S'))
    {
        return None;
    }
    pos += 2;
    if !chars.get(pos).is_some_and(|c| c.is_whitespace()) {
        return None;
    }
    while chars.get(pos).is_some_and(|c| c.is_whitespace()) {
        pos += 1;
    }
    let type_start = pos;
    while chars.get(pos).is_some_and(|c| c.is_ascii_alphabetic()) {
        pos += 1;
    }
    let typ: String = chars[type_start..pos].iter().collect();
    if !["NUMERIC", "DECIMAL", "BIGNUMERIC", "BIGDECIMAL"]
        .iter()
        .any(|t| typ.eq_ignore_ascii_case(t))
    {
        return None;
    }
    while chars.get(pos).is_some_and(|c| c.is_whitespace()) {
        pos += 1;
    }
    if chars.get(pos) != Some(&')') {
        return None;
    }
    Some((value, typ, pos + 1))
}

fn bignumeric_array_numbers(
    chars: &[char],
    mut p: usize,
    numbers: &mut alloc::collections::BTreeMap<usize, (usize, String)>,
) -> Result<(), &'static str> {
    while chars.get(p).is_some_and(|c| c.is_whitespace()) {
        p += 1;
    }
    if chars.get(p) != Some(&'<') {
        return Ok(());
    }
    p += 1;
    while chars.get(p).is_some_and(|c| c.is_whitespace()) {
        p += 1;
    }
    let start = p;
    while chars.get(p).is_some_and(|c| c.is_ascii_alphabetic()) {
        p += 1;
    }
    let typ: String = chars[start..p].iter().collect();
    while chars.get(p).is_some_and(|c| c.is_whitespace()) {
        p += 1;
    }
    if !typ.eq_ignore_ascii_case("BIGNUMERIC") || chars.get(p) != Some(&'>') {
        return Ok(());
    }
    p += 1;
    while chars.get(p).is_some_and(|c| c.is_whitespace()) {
        p += 1;
    }
    if chars.get(p) != Some(&'[') {
        return Ok(());
    }
    let (items, _) = super::function_args(chars, p)?;
    let mut offset = p + 1;
    for item in items {
        crate::cancellation::check()?;
        let parts: Vec<char> = item.chars().collect();
        let mut begin = 0;
        loop {
            while parts.get(begin).is_some_and(|c| c.is_whitespace()) {
                begin += 1;
            }
            if let Some(end) = super::skip_comment(&parts, begin)? {
                begin = end;
            } else {
                break;
            }
        }
        let mut end = begin;
        while parts
            .get(end)
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | 'e' | 'E'))
        {
            end += 1;
        }
        let value: String = parts[begin..end].iter().collect();
        let mut tail = end;
        loop {
            while parts.get(tail).is_some_and(|c| c.is_whitespace()) {
                tail += 1;
            }
            if let Some(next) = super::skip_comment(&parts, tail)? {
                tail = next;
            } else {
                break;
            }
        }
        if tail == parts.len() && value.parse::<f64>().is_ok() {
            numbers.insert(offset + begin, (offset + end, value));
        }
        offset += parts.len() + 1;
    }
    Ok(())
}

pub(super) fn type_numbers(sql: &str) -> Result<(String, bool), &'static str> {
    crate::cancellation::check()?;
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut positional = 0usize;
    let mut named = false;
    let mut last_word = String::new();
    let mut type_depth = Vec::new();
    let mut order_stack = Vec::new();
    let mut order_by = false;
    let mut next_cancel_check = 0;
    let mut bignumeric_numbers = alloc::collections::BTreeMap::new();
    let mut sample_method = false;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if let Some((end, value)) = bignumeric_numbers.remove(&i) {
            out.push_str(&format!("BIGNUMERIC '{value}'"));
            i = end;
            last_word.clear();
            continue;
        }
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
            sample_method = last_word == "TABLESAMPLE"
                && matches!(upper.as_str(), "SYSTEM" | "BERNOULLI" | "RESERVOIR");
            if upper == "ARRAY" {
                bignumeric_array_numbers(&chars, i, &mut bignumeric_numbers)?;
            }
            if matches!(upper.as_str(), "CAST" | "SAFE_CAST")
                && let Some((value, typ, end)) = decimal_cast_literal(&chars, i)
            {
                out.push_str(&format!("{word}('{value}' AS {typ})"));
                i = end;
                last_word.clear();
                continue;
            }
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
                sample_method
                    || matches!(
                        last_word.as_str(),
                        "NUMERIC"
                            | "DECIMAL"
                            | "BIGNUMERIC"
                            | "BIGDECIMAL"
                            | "STRING"
                            | "BYTES"
                            | "TIMESTAMP"
                            | "VECTOR"
                    )
                    || type_depth.last().copied().unwrap_or(false),
            );
            sample_method = false;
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

pub(super) fn decode_string(value: &str, quote: char, raw: bool) -> Result<String, &'static str> {
    String::from_utf8(decode_literal(value, quote, raw, true)?)
        .map_err(|_| "invalid UTF-8 string literal")
}

pub(super) fn decode_bytes(value: &str, quote: char, raw: bool) -> Result<Vec<u8>, &'static str> {
    decode_literal(value, quote, raw, false)
}

fn decode_literal(
    value: &str,
    quote: char,
    raw: bool,
    unicode_escapes: bool,
) -> Result<Vec<u8>, &'static str> {
    let chars: Vec<char> = value.chars().collect();
    let mut bytes = Vec::with_capacity(value.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if c == quote && chars.get(i) == Some(&quote) {
            i += 1;
            bytes.push(c as u8);
        } else if c == '\\' && !raw {
            let escaped = *chars.get(i).ok_or("invalid string escape")?;
            i += 1;
            let byte = match escaped {
                'a' => 7,
                'b' => 8,
                'f' => 12,
                'n' => 10,
                'r' => 13,
                't' => 9,
                'v' => 11,
                '\\' => b'\\',
                '\'' => b'\'',
                '"' => b'"',
                '?' => b'?',
                '`' => b'`',
                'x' | 'X' => {
                    let mut value = 0;
                    for _ in 0..2 {
                        value = value * 16
                            + chars
                                .get(i)
                                .and_then(|c| c.to_digit(16))
                                .ok_or("invalid hexadecimal escape")?;
                        i += 1;
                    }
                    if unicode_escapes {
                        let mut buffer = [0; 4];
                        bytes.extend_from_slice(
                            char::from_u32(value)
                                .ok_or("invalid hexadecimal escape")?
                                .encode_utf8(&mut buffer)
                                .as_bytes(),
                        );
                        continue;
                    }
                    value as u8
                }
                '0'..='3' => {
                    let mut value = escaped.to_digit(8).unwrap();
                    for _ in 0..2 {
                        value = value * 8
                            + chars
                                .get(i)
                                .and_then(|c| c.to_digit(8))
                                .ok_or("invalid octal escape")?;
                        i += 1;
                    }
                    if unicode_escapes {
                        let mut buffer = [0; 4];
                        bytes.extend_from_slice(
                            char::from_u32(value)
                                .ok_or("invalid octal escape")?
                                .encode_utf8(&mut buffer)
                                .as_bytes(),
                        );
                        continue;
                    }
                    u8::try_from(value).map_err(|_| "invalid octal escape")?
                }
                'u' | 'U' => {
                    if !unicode_escapes {
                        return Err("Unicode escapes are not allowed in bytes literals");
                    }
                    let mut value = 0;
                    for _ in 0..if escaped == 'u' { 4 } else { 8 } {
                        value = value * 16
                            + chars
                                .get(i)
                                .and_then(|c| c.to_digit(16))
                                .ok_or("invalid Unicode escape")?;
                        i += 1;
                    }
                    let ch = char::from_u32(value).ok_or("invalid Unicode escape")?;
                    let mut buffer = [0; 4];
                    bytes.extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
                    continue;
                }
                _ => return Err("invalid string escape"),
            };
            bytes.push(byte);
        } else {
            let mut buffer = [0; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
        }
    }
    Ok(bytes)
}

pub(super) fn normalize_triple(sql: &str) -> Result<alloc::borrow::Cow<'_, str>, &'static str> {
    if !sql.contains("'''") && !sql.contains("\"\"\"") {
        return Ok(alloc::borrow::Cow::Borrowed(sql));
    }
    use core::fmt::Write;
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    while i < chars.len() {
        if i.is_multiple_of(1024) {
            crate::cancellation::check()?;
        }
        if let Some(end) = super::skip_comment(&chars, i)? {
            out.extend(&chars[i..end]);
            i = end;
            continue;
        }
        let quote = chars[i];
        if !matches!(quote, '\'' | '"' | '`') {
            out.push(quote);
            i += 1;
            continue;
        }
        if quote == '`' || chars.get(i + 1) != Some(&quote) || chars.get(i + 2) != Some(&quote) {
            let end =
                super::skip_quoted(&chars, i).ok_or("unterminated quoted string or identifier")?;
            out.extend(&chars[i..end]);
            i = end;
            continue;
        }
        let mut prefix = i;
        while prefix > 0 && i - prefix < 2 && matches!(chars[prefix - 1], 'r' | 'R' | 'b' | 'B') {
            prefix -= 1;
        }
        if prefix > 0 && (chars[prefix - 1].is_ascii_alphanumeric() || chars[prefix - 1] == '_') {
            prefix = i;
        }
        let flags: String = chars[prefix..i].iter().collect();
        let raw = flags.eq_ignore_ascii_case("r")
            || flags.eq_ignore_ascii_case("br")
            || flags.eq_ignore_ascii_case("rb");
        let bytes = flags.eq_ignore_ascii_case("b")
            || flags.eq_ignore_ascii_case("br")
            || flags.eq_ignore_ascii_case("rb");
        if !flags.is_empty() && !raw && !bytes {
            prefix = i;
        }
        out.truncate(out.len() - (i - prefix));
        let start = i + 3;
        i = start;
        while i < chars.len() {
            if i.is_multiple_of(1024) {
                crate::cancellation::check()?;
            }
            if chars[i] == '\\' && i + 1 < chars.len() {
                i += 2;
            } else if chars[i] == quote
                && chars.get(i + 1) == Some(&quote)
                && chars.get(i + 2) == Some(&quote)
            {
                break;
            } else {
                i += 1;
            }
        }
        if i == chars.len() {
            return Err("unterminated quoted string or identifier");
        }
        let value: String = chars[start..i].iter().collect();
        if bytes {
            let decoded = decode_bytes(&value, '\0', raw)?;
            out.push_str("b'");
            for byte in decoded {
                write!(out, "\\x{byte:02x}").map_err(|_| "invalid bytes literal")?;
            }
        } else {
            let decoded = decode_string(&value, '\0', raw)?;
            out.push('\'');
            for c in decoded.chars() {
                if c == '\\' || c == '\'' {
                    out.push('\\');
                }
                out.push(c);
            }
        }
        out.push('\'');
        i += 3;
    }
    Ok(alloc::borrow::Cow::Owned(out))
}

#[cfg(test)]
mod tests {
    use super::decode_string;

    #[test]
    fn string_escapes_validate_utf8_and_preserve_raw_content() {
        assert_eq!(
            decode_string(r"a\n\t\x41\u00E9", '\'', false).unwrap(),
            "a\n\tAé"
        );
        assert_eq!(decode_string(r"a\n", '\'', true).unwrap(), r"a\n");
        assert_eq!(decode_string("a''b", '\'', false).unwrap(), "a'b");
        assert_eq!(decode_string(r"\xFF", '\'', false).unwrap(), "ÿ");
        assert!(decode_string(r"\q", '\'', false).is_err());
    }
}
