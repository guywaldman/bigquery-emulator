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
        if precision[1..].parse::<u32>().ok()? > 10_000 {
            return Some("error('FORMAT precision exceeds limit')".into());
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

pub(crate) fn text_format(args: &[String]) -> Option<String> {
    let [format, value] = args else { return None };
    let quote = format.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let format = format.strip_prefix(quote)?.strip_suffix(quote)?;
    if format != "%t" && format != "%T" {
        return None;
    }
    Some(format!("bq_format_text({value}, {})", format == "%T"))
}
