use alloc::{format, string::String};

pub(crate) struct Instr<'a> {
    value: &'a str,
    pattern: &'a str,
    position: &'a str,
    occurrence: &'a str,
}

impl<'a> Instr<'a> {
    pub(crate) fn parse(args: &'a [String]) -> Option<Self> {
        let (value, pattern, position, occurrence) = match args {
            [value, pattern] => (value.as_str(), pattern.as_str(), "1", "1"),
            [value, pattern, position] => {
                (value.as_str(), pattern.as_str(), position.as_str(), "1")
            }
            [value, pattern, position, occurrence] => (
                value.as_str(),
                pattern.as_str(),
                position.as_str(),
                occurrence.as_str(),
            ),
            _ => return None,
        };
        Some(Self {
            value,
            pattern,
            position,
            occurrence,
        })
    }

    pub(crate) fn render(&self) -> String {
        format!(
            "bq_instr({}, {}, {}, {})",
            self.value, self.pattern, self.position, self.occurrence
        )
    }
}

pub(crate) fn grouped_format(args: &[String]) -> Option<String> {
    let [format, value] = args else { return None };
    let quote = format.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let format = format
        .strip_prefix(quote)?
        .strip_suffix(quote)?
        .replace("\\'", "'")
        .replace("''", "'");
    let spec = format.strip_prefix('%')?;
    let mut chars = spec.chars().peekable();
    let mut flags = String::new();
    while chars.peek().is_some_and(|c| "'-+ 0#".contains(*c)) {
        flags.push(chars.next()?);
    }
    let mut width = String::new();
    while chars.peek().is_some_and(char::is_ascii_digit) {
        width.push(chars.next()?);
    }
    let width = if width.is_empty() {
        0
    } else {
        width.parse::<u32>().ok()?
    };
    if width > 10_000 {
        return Some("error('FORMAT width exceeds limit')".into());
    }
    let mut precision = String::new();
    if chars.peek() == Some(&'.') {
        precision.push(chars.next()?);
        while chars.peek().is_some_and(char::is_ascii_digit) {
            precision.push(chars.next()?);
        }
    }
    let kind = chars.next()?;
    if !matches!(
        kind,
        'd' | 'i' | 'f' | 'F' | 'e' | 'E' | 'g' | 'G' | 'o' | 'x' | 'X'
    ) || chars.next().is_some()
    {
        return None;
    }
    if !precision.is_empty() && precision[1..].parse::<u32>().ok()? > 10_000 {
        if matches!(kind, 'g' | 'G') && !flags.contains('#') {
            precision = ".1074".into();
        } else {
            return Some("error('FORMAT precision exceeds limit')".into());
        }
    }
    if matches!(kind, 'g' | 'G') && precision == ".0" {
        precision = ".1".into();
    }
    let base_flags: String = flags
        .chars()
        .filter(|c| matches!(c, '+' | ' ' | '#'))
        .collect();
    let base = format!("%{base_flags}{precision}{kind}");
    let align = if flags.contains('-') {
        "left"
    } else if flags.contains('0') {
        "zero"
    } else {
        "right"
    };
    let (group, rendered) = match kind {
        'o' | 'x' | 'X' => {
            let negative_flags: String = base_flags.chars().filter(|&c| c == '#').collect();
            let negative_base = format!("%{negative_flags}{precision}{kind}");
            let rendered = format!(
                "CASE WHEN v < 0 THEN '-' || printf('{negative_base}', -CAST(v AS HUGEINT)) ELSE printf('{base}', v) END"
            );
            (
                match (kind, flags.contains('\'')) {
                    ('o', true) => "octal",
                    ('o', false) => "none",
                    (_, true) => "hex",
                    (_, false) => "hex_none",
                },
                format!("(SELECT {rendered} FROM (SELECT {value} AS v))"),
            )
        }
        'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
            let rendered = format!(
                "(SELECT printf('{base}', CASE WHEN v = 0 THEN 0.0 ELSE v END) FROM (SELECT {value} AS v))"
            );
            (
                if flags.contains('\'') {
                    "decimal"
                } else {
                    "none"
                },
                rendered,
            )
        }
        _ => (
            if flags.contains('\'') {
                "decimal"
            } else {
                "none"
            },
            format!("printf('{base}', {value})"),
        ),
    };
    Some(format!(
        "bq_format_grouped({rendered}, {width}, '{align}', '{group}')"
    ))
}

pub(crate) fn dynamic_format(args: &[String]) -> Option<String> {
    let format = args.first()?;
    let quote = format.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let raw = format
        .strip_prefix(quote)?
        .strip_suffix(quote)?
        .replace("\\'", "'")
        .replace("''", "'");
    let spec = raw.strip_prefix('%')?;
    let mut chars = spec.chars().peekable();
    let mut flags = String::new();
    while chars.peek().is_some_and(|c| "'-+ 0#".contains(*c)) {
        flags.push(chars.next()?);
    }
    let dynamic_width = chars.peek() == Some(&'*');
    let mut width = String::new();
    if dynamic_width {
        chars.next();
    } else {
        while chars.peek().is_some_and(char::is_ascii_digit) {
            width.push(chars.next()?);
        }
    }
    if chars.next()? != '.' || chars.next()? != '*' {
        return None;
    }
    let kind = chars.next()?;
    if !matches!(kind, 'f' | 'F' | 'e' | 'E' | 'g' | 'G' | 's') || chars.next().is_some() {
        return None;
    }
    let expected = if dynamic_width { 4 } else { 3 };
    if args.len() != expected {
        return None;
    }
    let (width_expr, precision, value) = if dynamic_width {
        (args[1].as_str(), args[2].as_str(), args[3].as_str())
    } else {
        (
            if width.is_empty() { "0" } else { &width },
            args[1].as_str(),
            args[2].as_str(),
        )
    };
    let grouped = flags.contains('\'');
    if grouped && kind == 's' {
        return None;
    }
    let base_flags: String = flags.chars().filter(|c| *c != '\'').collect();
    let precision_limit = if matches!(kind, 'g' | 'G') && !flags.contains('#') {
        "LEAST(p, 1074)"
    } else {
        "p"
    };
    let effective = format!("CAST(CASE WHEN p < 0 THEN 6 ELSE {precision_limit} END AS INTEGER)");
    let (rendered, no_precision) = if grouped {
        let numeric_flags: String = base_flags
            .chars()
            .filter(|c| matches!(c, '+' | ' ' | '#'))
            .collect();
        let spec = format!("%{numeric_flags}.*{kind}");
        (format!("printf('{spec}', {effective}, v)"), String::new())
    } else {
        let spec = format!("%{base_flags}*.*{kind}");
        let plain = format!("%{base_flags}*{kind}");
        (
            format!("printf('{spec}', CAST(w AS INTEGER), {effective}, v)"),
            format!("printf('{plain}', CAST(w AS INTEGER), v)"),
        )
    };
    let rendered = if kind == 's' {
        format!("CASE WHEN p < 0 THEN {no_precision} ELSE {rendered} END")
    } else {
        rendered
    };
    let rendered = if grouped {
        let align: &str = if flags.contains('-') {
            "'left'"
        } else if flags.contains('0') {
            "CASE WHEN w < 0 THEN 'left' ELSE 'zero' END"
        } else {
            "CASE WHEN w < 0 THEN 'left' ELSE 'right' END"
        };
        format!("bq_format_grouped({rendered}, abs(w), {align}, 'decimal')")
    } else {
        rendered
    };
    let precision_guard = if matches!(kind, 'g' | 'G') && !flags.contains('#') {
        "FALSE"
    } else {
        "p > 10000"
    };
    Some(format!(
        "(SELECT CASE WHEN w IS NULL OR p IS NULL THEN NULL WHEN w < -10000 OR w > 10000 OR {precision_guard} THEN error('FORMAT width or precision exceeds limit') ELSE {rendered} END FROM (SELECT {width_expr} AS w, {precision} AS p, {value} AS v))"
    ))
}

pub(crate) fn text_format(args: &[String]) -> Option<String> {
    let [format, value] = args else { return None };
    let quote = format.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let format = format
        .strip_prefix(quote)?
        .strip_suffix(quote)?
        .strip_prefix('%')?;
    let left = format.starts_with('-');
    let format = if left { &format[1..] } else { format };
    let width: String = format.chars().take_while(char::is_ascii_digit).collect();
    let rest = format.strip_prefix(&width)?;
    let (precision, rest) = if let Some(rest) = rest.strip_prefix('.') {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        (
            Some(digits.parse::<u32>().ok()?),
            rest.strip_prefix(&digits)?,
        )
    } else {
        (None, rest)
    };
    if !matches!(rest, "t" | "T") {
        return None;
    }
    let width = if width.is_empty() {
        0
    } else {
        width.parse::<u32>().ok()?
    };
    if width > 10_000 || precision.is_some_and(|p| p > 10_000) {
        return Some("error('FORMAT width or precision exceeds limit')".into());
    }
    let mut result = format!("coalesce(bq_format_text({value}, {}), 'NULL')", rest == "T");
    if let Some(precision) = precision {
        result = format!("substr({result}, 1, {precision})");
    }
    if width > 0 {
        result = format!(
            "bq_scalar_{}({result}, CAST({width} AS BIGINT), ' ')",
            if left { "rpad" } else { "lpad" }
        );
    }
    Some(result)
}

pub(crate) fn unwrap_collation(value: &str) -> Option<(String, String)> {
    let value = value.trim();
    if !value.get(..7)?.eq_ignore_ascii_case("COLLATE") {
        return None;
    }
    let chars: alloc::vec::Vec<char> = value.chars().collect();
    let open = chars.iter().position(|c| !c.is_whitespace() && *c == '(')?;
    let (args, end) = crate::lexer::function_args(&chars, open).ok()?;
    if end != chars.len() || args.len() != 2 {
        return None;
    }
    Some((args[0].clone(), args[1].clone()))
}

pub(crate) fn collated_affix(
    function: &str,
    args: &[String],
) -> Option<Result<String, &'static str>> {
    let (left, right, replacement) = match args {
        [left, right] => (left, right, None),
        [left, right, replacement] => (left, right, Some(replacement)),
        _ => return None,
    };
    let first = unwrap_collation(left);
    let second = unwrap_collation(right);
    if first.is_none() && second.is_none() {
        return None;
    }
    if let (Some((_, a)), Some((_, b))) = (&first, &second)
        && !a.eq_ignore_ascii_case(b)
    {
        return Some(Err("Conflicting collations"));
    }
    let spec = first.as_ref().or(second.as_ref()).unwrap().1.clone();
    let a = first.map_or_else(|| left.clone(), |(value, _)| value);
    let b = second.map_or_else(|| right.clone(), |(value, _)| value);
    let extra = replacement.map_or_else(String::new, |value| format!(", {value}"));
    Some(Ok(format!(
        "bq_collated_{}({a}, {b}{extra}, {spec})",
        function.to_ascii_lowercase()
    )))
}

pub(crate) fn collated_instr(args: &[String]) -> Option<Result<String, &'static str>> {
    let (left, right, position, occurrence) = match args {
        [a, b] => (a, b, "1", "1"),
        [a, b, p] => (a, b, p.as_str(), "1"),
        [a, b, p, n] => (a, b, p.as_str(), n.as_str()),
        _ => return None,
    };
    let first = unwrap_collation(left);
    let second = unwrap_collation(right);
    if first.is_none() && second.is_none() {
        return None;
    }
    if let (Some((_, a)), Some((_, b))) = (&first, &second)
        && !a.eq_ignore_ascii_case(b)
    {
        return Some(Err("Conflicting collations"));
    }
    let spec = first.as_ref().or(second.as_ref()).unwrap().1.clone();
    let value = first.map_or_else(|| left.clone(), |(value, _)| value);
    let pattern = second.map_or_else(|| right.clone(), |(value, _)| value);
    Some(Ok(format!(
        "bq_collated_instr({value}, {pattern}, {position}, {occurrence}, {spec})"
    )))
}
