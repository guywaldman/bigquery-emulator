use alloc::string::String;

pub(super) fn end(chars: &[char], start: usize) -> Result<Option<usize>, &'static str> {
    let mut i = start;
    let mut operand = false;
    let mut next_check = start;
    loop {
        if i >= next_check {
            super::cancellation::check()?;
            next_check = i.saturating_add(1024);
        }
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        if i >= chars.len() {
            return Ok(None);
        }
        if let Some(end) = super::lexer::skip_comment(chars, i)? {
            i = end;
            continue;
        }
        if operand && chars[i].is_ascii_alphabetic() {
            let begin = i;
            while chars.get(i).is_some_and(|c| c.is_ascii_alphabetic()) {
                i += 1;
            }
            let unit: String = chars[begin..i].iter().collect();
            if [
                "YEAR",
                "QUARTER",
                "MONTH",
                "WEEK",
                "DAY",
                "HOUR",
                "MINUTE",
                "SECOND",
                "MILLISECOND",
                "MICROSECOND",
            ]
            .iter()
            .any(|part| unit.eq_ignore_ascii_case(part))
                && chars
                    .get(i)
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
            {
                return Ok(Some(begin));
            }
            return Ok(None);
        }
        if !operand && matches!(chars[i], '+' | '-') {
            i += 1;
            continue;
        }
        if operand && matches!(chars[i], '+' | '-' | '*' | '/' | '%') {
            operand = false;
            i += 1;
            continue;
        }
        if operand {
            return Ok(None);
        }
        if chars[i] == '(' {
            i = super::lexer::parenthesis_end(chars, i)?;
        } else if chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '@' | '?') {
            i += 1;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
            {
                i += 1;
            }
            let mut next = i;
            while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                next += 1;
            }
            if chars.get(next) == Some(&'(') {
                i = super::lexer::parenthesis_end(chars, next)?;
            }
        } else {
            return Ok(None);
        }
        operand = true;
    }
}

pub(super) fn native_constant(expression: &str, unit: &str) -> bool {
    let Ok(value) = expression.trim().parse::<i128>() else {
        return false;
    };
    let limit = match unit.to_ascii_uppercase().as_str() {
        "YEAR" => 10_000,
        "QUARTER" => 40_000,
        "MONTH" => 120_000,
        "WEEK" => 522_857,
        "DAY" => 3_660_000,
        "HOUR" => 87_840_000,
        "MINUTE" => 5_270_400_000,
        "SECOND" => 316_224_000_000,
        "MILLISECOND" => 316_224_000_000_000,
        "MICROSECOND" => 316_224_000_000_000_000,
        _ => return false,
    };
    (-limit..=limit).contains(&value)
}
