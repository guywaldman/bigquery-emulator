use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Null,
    Int,
    UInt,
    Numeric,
    Big,
    Float,
    String,
    Bool,
}

fn kind(value: &str) -> Option<Kind> {
    let v = value.trim();
    let upper = v.to_ascii_uppercase();
    let chars: Vec<char> = v.chars().collect();
    if chars.first().is_some_and(|c| matches!(c, '\'' | '"'))
        && super::skip_quoted(&chars, 0) == Some(chars.len())
    {
        return Some(Kind::String);
    }
    if upper == "TRUE" || upper == "FALSE" {
        return Some(Kind::Bool);
    }
    if upper == "NULL" {
        return Some(Kind::Null);
    }
    for (prefix, k) in [
        ("BIGNUMERIC ", Kind::Big),
        ("BIGDECIMAL ", Kind::Big),
        ("NUMERIC ", Kind::Numeric),
        ("DECIMAL ", Kind::Numeric),
    ] {
        if upper.starts_with(prefix) {
            let rest = v[prefix.len()..].trim();
            let chars: Vec<char> = rest.chars().collect();
            if chars.first().is_some_and(|c| matches!(c, '\'' | '"'))
                && super::skip_quoted(&chars, 0) == Some(chars.len())
            {
                return Some(k);
            }
            return None;
        }
    }
    if upper.starts_with("CAST(") || upper.starts_with("SAFE_CAST(") {
        let chars: Vec<char> = v.chars().collect();
        let open = v.find('(')?;
        if super::function_args(&chars, open).ok()?.1 != chars.len() {
            return None;
        }
        for (suffix, k) in [
            (" AS BIGNUMERIC)", Kind::Big),
            (" AS BIGDECIMAL)", Kind::Big),
            (" AS NUMERIC)", Kind::Numeric),
            (" AS DECIMAL)", Kind::Numeric),
            (" AS INT64)", Kind::Int),
            (" AS UINT32)", Kind::UInt),
            (" AS UINT64)", Kind::UInt),
            (" AS STRING)", Kind::String),
            (" AS BOOL)", Kind::Bool),
            (" AS BOOLEAN)", Kind::Bool),
            (" AS FLOAT64)", Kind::Float),
            (" AS DOUBLE)", Kind::Float),
            (" AS FLOAT)", Kind::Float),
        ] {
            if upper.ends_with(suffix) {
                return Some(k);
            }
        }
    }
    if !v
        .as_bytes()
        .first()
        .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.'))
    {
        return None;
    }
    if v.parse::<i64>().is_ok() {
        return Some(Kind::Int);
    }
    if v.parse::<f64>().is_ok() {
        return Some(Kind::Float);
    }
    None
}

fn promote(values: &mut [String], union: bool) -> Result<(), &'static str> {
    let Some(kinds): Option<Vec<_>> = values.iter().map(|v| kind(v)).collect() else {
        return Ok(());
    };
    if kinds.contains(&Kind::Bool) && kinds.iter().any(|k| !matches!(k, Kind::Bool | Kind::Null)) {
        return Ok(());
    }
    if kinds.contains(&Kind::String)
        && kinds.iter().any(|k| {
            matches!(
                k,
                Kind::Int | Kind::UInt | Kind::Numeric | Kind::Big | Kind::Float
            )
        })
    {
        return Err("incompatible literal types");
    }
    if !kinds.contains(&Kind::Big) {
        if kinds.contains(&Kind::Numeric)
            && values.iter().zip(&kinds).all(|(value, kind)| {
                if *kind != Kind::Float {
                    return true;
                }
                numeric_literal_fits(value)
            })
        {
            for (value, kind) in values.iter_mut().zip(kinds) {
                if kind == Kind::Float {
                    *value = format!("CAST('{}' AS NUMERIC)", value.trim());
                }
            }
        }
        return Ok(());
    }
    let float = values.iter().zip(&kinds).any(|(value, kind)| {
        *kind == Kind::Float && (!union || value.trim().parse::<f64>().is_err())
    });
    for (value, kind) in values.iter_mut().zip(kinds) {
        if !float && kind == Kind::Float {
            *value = format!("CAST('{}' AS BIGNUMERIC)", value.trim());
        } else if float && kind == Kind::Big {
            *value = format!("CAST({value} AS FLOAT64)");
        } else if !float && matches!(kind, Kind::Int | Kind::Numeric) {
            *value = format!("CAST({value} AS BIGNUMERIC)");
        }
    }
    Ok(())
}

fn numeric_literal_fits(value: &str) -> bool {
    let value = value.trim().trim_start_matches(['+', '-']);
    let (mantissa, exponent) = if let Some((mantissa, exponent)) = value.split_once(['e', 'E']) {
        let Ok(exponent) = exponent.parse::<i32>() else {
            return false;
        };
        (mantissa, exponent)
    } else {
        (value, 0)
    };
    let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if integer.is_empty() && fraction.is_empty()
        || !integer
            .bytes()
            .chain(fraction.bytes())
            .all(|c| c.is_ascii_digit())
    {
        return false;
    }
    let digits = format!("{integer}{fraction}");
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return true;
    }
    let trimmed = significant.trim_end_matches('0');
    let Some(scale) = (fraction.len() as i64)
        .checked_sub(i64::from(exponent))
        .and_then(|n| n.checked_sub((significant.len() - trimmed.len()) as i64))
    else {
        return false;
    };
    scale <= 9 && (trimmed.len() as i64 - scale).max(0) <= 29
}

fn numeric_token(chars: &[char]) -> bool {
    if chars.is_empty() || chars.len() > 128 || !chars[0].is_ascii_digit() {
        return false;
    }
    let value: String = chars.iter().collect();
    value.parse::<f64>().is_ok()
}

fn mixed_binary(chars: &[char], start: usize, end: usize) -> bool {
    let mut left = start;
    while left > 0 && chars[left - 1].is_whitespace() {
        left -= 1;
    }
    let mut right = end;
    while chars.get(right).is_some_and(|c| c.is_whitespace()) {
        right += 1;
    }
    let op = |c: char| matches!(c, '+' | '-' | '*' | '/' | '=' | '<' | '>' | '!');
    if left > 0 && op(chars[left - 1]) && !chars[..left].ends_with(&['*', '/']) {
        while left > 0 && op(chars[left - 1]) {
            left -= 1;
        }
        while left > 0 && chars[left - 1].is_whitespace() {
            left -= 1;
        }
        let end = left;
        while left > 0
            && (chars[left - 1].is_ascii_alphanumeric() || matches!(chars[left - 1], '_' | '.'))
        {
            left -= 1;
        }
        if numeric_token(&chars[left..end]) {
            return true;
        }
    }
    // A preceding word can be a typed literal prefix, such as DATE or NUMERIC.
    let word_end = left;
    while left > 0 && (chars[left - 1].is_ascii_alphanumeric() || chars[left - 1] == '_') {
        left -= 1;
    }
    let typed = [
        "DATE",
        "TIME",
        "DATETIME",
        "TIMESTAMP",
        "NUMERIC",
        "DECIMAL",
        "BIGNUMERIC",
        "BIGDECIMAL",
        "JSON",
        "INTERVAL",
        "B",
        "R",
        "BR",
        "RB",
    ]
    .iter()
    .any(|word| {
        chars[left..word_end]
            .iter()
            .copied()
            .map(|c| c.to_ascii_uppercase())
            .eq(word.chars())
    });
    if !typed
        && chars.get(right).is_some_and(|c| op(*c))
        && !chars[right..].starts_with(&['-', '-'])
        && !chars[right..].starts_with(&['/', '*'])
    {
        while chars.get(right).is_some_and(|c| op(*c)) {
            right += 1;
        }
        while chars.get(right).is_some_and(|c| c.is_whitespace()) {
            right += 1;
        }
        let start = right;
        while chars
            .get(right)
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
        {
            right += 1;
        }
        if numeric_token(&chars[start..right]) {
            return true;
        }
    }
    false
}

fn normalize_struct_values(
    values: &[String],
    depth: usize,
) -> Result<Option<Vec<String>>, &'static str> {
    if !values.iter().any(|value| {
        value
            .trim()
            .get(..6)
            .is_some_and(|word| word.eq_ignore_ascii_case("STRUCT"))
    }) || values.iter().any(|value| {
        let value = value.trim();
        !value.eq_ignore_ascii_case("NULL")
            && !value
                .get(..6)
                .is_some_and(|word| word.eq_ignore_ascii_case("STRUCT"))
    }) {
        return Ok(None);
    }
    crate::array_struct::normalize(values, depth)
}

pub(super) fn rewrite(sql: &str) -> Result<Cow<'_, str>, &'static str> {
    crate::cancellation::check()?;
    if !sql.contains('\'')
        && !sql.contains('"')
        && !sql
            .as_bytes()
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"STRUCT"))
        && !sql
            .as_bytes()
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"UINT64"))
        && !sql
            .as_bytes()
            .windows(10)
            .any(|w| w.eq_ignore_ascii_case(b"BIGNUMERIC") || w.eq_ignore_ascii_case(b"BIGDECIMAL"))
        && !sql
            .as_bytes()
            .windows(7)
            .any(|w| w.eq_ignore_ascii_case(b"NUMERIC"))
    {
        return Ok(Cow::Borrowed(sql));
    }
    fn inner(sql: &str, depth: usize) -> Result<String, &'static str> {
        crate::cancellation::check()?;
        if depth > 64 {
            return Err("SQL nesting limit exceeded");
        }
        let chars: Vec<char> = sql.chars().collect();
        let mut out = String::with_capacity(sql.len());
        let mut i = 0;
        let mut nesting = 0usize;
        let mut unions = Vec::new();
        let mut next_cancel_check = 0;
        while i < chars.len() {
            if i >= next_cancel_check {
                crate::cancellation::check()?;
                next_cancel_check = i.saturating_add(1024);
            }
            if let Some(end) = super::skip_comment(&chars, i)? {
                out.extend(chars[i..end].iter());
                i = end;
                continue;
            }
            if matches!(chars[i], '\'' | '"' | '`') {
                let end = super::skip_quoted(&chars, i)
                    .ok_or("unterminated quoted string or identifier")?;
                if chars[i] != '`' && mixed_binary(&chars, i, end) {
                    return Err("incompatible literal types");
                }
                out.extend(chars[i..end].iter());
                i = end;
                continue;
            }
            if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
                let start = i;
                i += 1;
                while chars
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let mut open = i;
                while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                    open += 1;
                }
                if nesting == 0 && word.eq_ignore_ascii_case("UNION") && open > i {
                    let mut end = open;
                    while chars.get(end).is_some_and(char::is_ascii_alphabetic) {
                        end += 1;
                    }
                    let modifier: String = chars[open..end].iter().collect();
                    if (modifier.eq_ignore_ascii_case("ALL")
                        || modifier.eq_ignore_ascii_case("DISTINCT"))
                        && chars.get(end).is_some_and(|c| c.is_whitespace())
                    {
                        let offset = out.len();
                        out.extend(chars[start..end].iter());
                        unions.push(offset..out.len());
                        i = end;
                        continue;
                    }
                }
                if word.eq_ignore_ascii_case("CASE") {
                    let rest = &chars[start..];
                    let tokens = crate::recursive_sets::tokens(rest)?;
                    let mut case_depth = 0usize;
                    let mut branch = None;
                    let mut ranges = Vec::new();
                    let mut finish = None;
                    for token in tokens.iter().filter(|t| t.depth == 0) {
                        match token.word.as_str() {
                            "CASE" => case_depth += 1,
                            "END" => {
                                if case_depth == 1 {
                                    if let Some(begin) = branch.take() {
                                        ranges.push((begin, token.start));
                                    }
                                    finish = Some(token.end);
                                    break;
                                }
                                case_depth = case_depth.saturating_sub(1);
                            }
                            "WHEN" if case_depth == 1 => {
                                if let Some(begin) = branch.take() {
                                    ranges.push((begin, token.start));
                                }
                            }
                            "THEN" if case_depth == 1 => branch = Some(token.end),
                            "ELSE" if case_depth == 1 => {
                                if let Some(begin) = branch.take() {
                                    ranges.push((begin, token.start));
                                }
                                branch = Some(token.end);
                            }
                            _ => {}
                        }
                    }
                    if let Some(finish) = finish {
                        let mut values: Vec<String> = ranges
                            .iter()
                            .map(|(a, b)| {
                                rest[*a..*b].iter().collect::<String>().trim().to_string()
                            })
                            .collect();
                        if values.iter().any(|v| kind(v) == Some(Kind::Big))
                            && values.iter().all(|v| kind(v).is_some())
                        {
                            promote(&mut values, false)?;
                            let mut cursor = 0;
                            for ((a, b), value) in ranges.iter().zip(values) {
                                out.extend(rest[cursor..*a].iter());
                                out.push(' ');
                                out.push_str(&value);
                                out.push(' ');
                                cursor = *b;
                            }
                            out.extend(rest[cursor..finish].iter());
                            i = start + finish;
                            continue;
                        }
                    }
                }
                let conditional = word.eq_ignore_ascii_case("IF");
                if (conditional
                    || word.eq_ignore_ascii_case("COALESCE")
                    || word.eq_ignore_ascii_case("IFNULL")
                    || word.eq_ignore_ascii_case("NULLIF")
                    || word.eq_ignore_ascii_case("LEAST")
                    || word.eq_ignore_ascii_case("GREATEST"))
                    && chars.get(open) == Some(&'(')
                {
                    let (args, end) = super::function_args(&chars, open)?;
                    let mut args = args
                        .iter()
                        .map(|a| inner(a, depth + 1))
                        .collect::<Result<Vec<_>, _>>()?;
                    if conditional && args.len() == 3 {
                        promote(&mut args[1..], false)?;
                        if let Some(values) = normalize_struct_values(&args[1..], depth + 1)? {
                            args[1..].clone_from_slice(&values);
                        }
                    } else if !conditional {
                        promote(&mut args, false)?;
                        if let Some(values) = normalize_struct_values(&args, depth + 1)? {
                            args = values;
                        }
                    }
                    out.push_str(&format!("{word}({})", args.join(", ")));
                    i = end;
                    continue;
                }
                out.push_str(&word);
                continue;
            }
            if chars[i] == '[' {
                let before = out.trim_end();
                let previous = before
                    .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or("");
                let array_context = before.chars().last().is_none_or(|c| {
                    !c.is_alphanumeric() && c != '_' && c != ')' && c != ']' && c != '>'
                }) || ["SELECT", "THEN", "ELSE", "RETURN", "IN"]
                    .iter()
                    .any(|word| previous.eq_ignore_ascii_case(word));
                if array_context {
                    let (values, end) = super::function_args(&chars, i)?;
                    let mut values = values
                        .iter()
                        .map(|a| inner(a, depth + 1))
                        .collect::<Result<Vec<_>, _>>()?;
                    promote(&mut values, false)?;
                    out.push('[');
                    out.push_str(&values.join(", "));
                    out.push(']');
                    i = end;
                    continue;
                }
            }
            if chars[i] == '(' {
                let mut start = i + 1;
                while chars.get(start).is_some_and(|c| c.is_whitespace()) {
                    start += 1;
                }
                if chars.get(start..start + 6).is_some_and(|s| {
                    s.iter()
                        .zip("SELECT".chars())
                        .all(|(a, b)| a.eq_ignore_ascii_case(&b))
                }) {
                    let end = super::lexer::parenthesis_end(&chars, i)?;
                    let body = &chars[i + 1..end - 1];
                    if (body.windows(7).any(|w| {
                        w.iter()
                            .zip("NUMERIC".chars())
                            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
                    }) || body.windows(6).any(|w| {
                        w.iter()
                            .zip("UINT64".chars())
                            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
                    })) && body.windows(5).any(|w| {
                        w.iter()
                            .zip("UNION".chars())
                            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
                    }) {
                        let body: String = body.iter().collect();
                        out.push('(');
                        out.push_str(&inner(&body, depth + 1)?);
                        out.push(')');
                        i = end;
                        continue;
                    }
                }
            }
            match chars[i] {
                '(' | '[' => nesting += 1,
                ')' | ']' => nesting = nesting.saturating_sub(1),
                _ => {}
            }
            out.push(chars[i]);
            i += 1;
        }
        if !unions.is_empty() {
            simple_union(&mut out, &unions)?;
        }
        Ok(out)
    }
    inner(sql, 0).map(Cow::Owned)
}

fn simple_union(sql: &mut String, unions: &[core::ops::Range<usize>]) -> Result<(), &'static str> {
    let mut start = 0;
    let mut parts = Vec::with_capacity(unions.len() + 1);
    for union in unions {
        parts.push(&sql[start..union.start]);
        start = union.end;
    }
    parts.push(&sql[start..]);
    let mut ctas_prefix = None;
    let first = parts[0].trim_start();
    if ["CREATE TABLE ", "CREATE OR REPLACE TABLE "]
        .iter()
        .any(|prefix| {
            first
                .get(..prefix.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        })
        && let Some((prefix, select)) = super::clause(first, "AS")
        && select
            .get(..6)
            .is_some_and(|s| s.eq_ignore_ascii_case("SELECT"))
    {
        ctas_prefix = Some(prefix);
        parts[0] = select;
    }
    let mut rows = Vec::with_capacity(parts.len());
    for part in &parts {
        let part = part.trim();
        let Some(prefix) = part.get(..6) else {
            return Ok(());
        };
        if !prefix.eq_ignore_ascii_case("SELECT") || !part[6..].starts_with(char::is_whitespace) {
            return Ok(());
        }
        let wrapped = format!("({}\n)", part[6..].trim());
        let chars: Vec<char> = wrapped.chars().collect();
        let (columns, end) = super::function_args(&chars, 0)?;
        if end != chars.len() || columns.is_empty() {
            return Ok(());
        }
        let mut row = Vec::new();
        for column in columns {
            let column = column.trim();
            if kind(column).is_some() {
                row.push((column.to_string(), String::new()));
                continue;
            }
            let Some(split) = column.rfind(char::is_whitespace) else {
                return Ok(());
            };
            let alias = column[split..].trim();
            if alias.is_empty() || !alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Ok(());
            }
            let prefix = column[..split].trim_end();
            let expr = if prefix
                .get(prefix.len().saturating_sub(3)..)
                .is_some_and(|s| s.eq_ignore_ascii_case(" AS"))
            {
                prefix[..prefix.len() - 3].trim_end()
            } else {
                prefix
            };
            if kind(expr).is_none() {
                return Ok(());
            }
            row.push((expr.to_string(), column[expr.len()..].to_string()));
        }
        if rows
            .first()
            .is_some_and(|first: &Vec<(String, String)>| first.len() != row.len())
        {
            return Ok(());
        }
        rows.push(row);
    }
    for column in 0..rows[0].len() {
        let mut values: Vec<String> = rows.iter().map(|row| row[column].0.clone()).collect();
        promote(&mut values, true)?;
        if values
            .iter()
            .any(|v| v.trim().to_ascii_uppercase().ends_with(" AS UINT64)"))
            && values.iter().all(|v| {
                matches!(kind(v), Some(Kind::Null | Kind::UInt)) || v.trim().parse::<u64>().is_ok()
            })
        {
            for value in &mut values {
                if value.trim().parse::<u64>().is_ok() {
                    *value = format!("CAST({value} AS UINT64)");
                }
            }
        }
        for (row, value) in rows.iter_mut().zip(values) {
            row[column].0 = value;
        }
    }
    let mut result = String::with_capacity(sql.len());
    if let Some(prefix) = ctas_prefix {
        result.push_str(prefix);
        result.push_str(" AS ");
    }
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            result.push(' ');
            result.push_str(&sql[unions[i - 1].clone()]);
            result.push(' ');
        }
        result.push_str("SELECT ");
        for (j, (value, alias)) in row.iter().enumerate() {
            if j > 0 {
                result.push_str(", ");
            }
            result.push_str(value);
            result.push_str(alias);
        }
    }
    *sql = result;
    Ok(())
}
