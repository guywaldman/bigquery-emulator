use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(super) fn rewrite(
    chars: &[char],
    start: usize,
    table: bool,
    depth: usize,
) -> Result<Option<(String, usize)>, &'static str> {
    crate::cancellation::check()?;
    let mut i = start;
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    let begin = i;
    while chars.get(i).is_some_and(|c| c.is_ascii_alphabetic()) {
        i += 1;
    }
    if !chars[begin..i]
        .iter()
        .collect::<String>()
        .eq_ignore_ascii_case("AS")
    {
        return Ok(None);
    }
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    let begin = i;
    while chars.get(i).is_some_and(|c| c.is_ascii_alphabetic()) {
        i += 1;
    }
    let kind: String = chars[begin..i].iter().collect();
    let is_struct = kind.eq_ignore_ascii_case("STRUCT");
    if !is_struct && !kind.eq_ignore_ascii_case("VALUE") {
        return Ok(None);
    }
    let projection = i;
    let mut level = 0usize;
    let mut next_cancel_check = i;
    while i < chars.len() {
        if i >= next_cancel_check {
            crate::cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = crate::skip_quoted(chars, i).ok_or("unterminated quote")?;
        } else if let Some(end) = crate::skip_comment(chars, i)? {
            i = end;
        } else if matches!(chars[i], '(' | '[') {
            level += 1;
            i += 1;
        } else if matches!(chars[i], ')' | ']') {
            if level == 0 {
                break;
            }
            level -= 1;
            i += 1;
        } else if level == 0 && (chars[i].is_ascii_alphabetic() || chars[i] == '_') {
            let word = i;
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            let keyword: String = chars[word..i].iter().collect();
            if [
                "FROM",
                "WHERE",
                "GROUP",
                "HAVING",
                "ORDER",
                "LIMIT",
                "QUALIFY",
                "WINDOW",
                "UNION",
                "EXCEPT",
                "INTERSECT",
            ]
            .iter()
            .any(|x| keyword.eq_ignore_ascii_case(x))
            {
                i = word;
                break;
            }
        } else {
            i += 1;
        }
    }
    let text: String = chars[projection..i].iter().collect();
    let wrapped: Vec<char> = format!("({text})").chars().collect();
    let (items, _) = crate::function_args(&wrapped, 0)?;
    if items.is_empty() || (!is_struct && items.len() != 1) {
        return Err("invalid value table projection");
    }
    if is_struct && table {
        return Ok(Some((format!("SELECT {text}"), i)));
    }
    if is_struct {
        if items.len() == 1 && items[0].trim() == "*" {
            return Ok(Some(("SELECT struct_pack(*COLUMNS(*)) ".to_string(), i)));
        }
        let mut fields = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let (expr, name) = field(item, index);
            if !crate::valid_struct_alias(&name) {
                return Err("invalid value table field name");
            }
            fields.push(format!(
                "{name} := {}",
                crate::rewrite_functions(expr, depth + 1)?
            ));
        }
        Ok(Some((
            format!("SELECT struct_pack({}) ", fields.join(", ")),
            i,
        )))
    } else {
        let (source, _) = field(&items[0], 0);
        let expr = crate::rewrite_functions(source, depth + 1)?;
        if table && expr.trim_start().starts_with("struct_pack(") {
            Ok(Some((format!("SELECT unnest({expr}) "), i)))
        } else {
            let source = source.trim();
            let upper = source.to_ascii_uppercase();
            let literal = source.starts_with(['\'', '"', '['])
                || source.parse::<f64>().is_ok()
                || ["NULL", "TRUE", "FALSE"]
                    .iter()
                    .any(|word| source.eq_ignore_ascii_case(word))
                || (upper.starts_with("CAST(")
                    && [" AS BIGINT)", " AS DOUBLE)"]
                        .iter()
                        .any(|suffix| upper.ends_with(suffix)));
            if table && !literal {
                return Err("dynamic value table projection is unsupported");
            }
            let alias = if table { scalar_alias(chars, i) } else { None };
            Ok(Some((
                match alias {
                    Some(alias) => format!("SELECT {expr} AS {} ", crate::ident(&alias)),
                    None => format!("SELECT {expr} "),
                },
                i,
            )))
        }
    }
}

fn field(item: &str, index: usize) -> (&str, String) {
    let item = item.trim();
    if let Some((expr, name)) = crate::clause(item, "AS") {
        return (expr, name.to_string());
    }
    if let Some((expr, name)) = item.rsplit_once(char::is_whitespace) {
        let expr = expr.trim_end();
        let name = name.trim();
        if !expr.is_empty()
            && !expr.ends_with(['+', '-', '*', '/', '%', '=', '<', '>'])
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return (expr, name.to_string());
        }
    }
    let name = item.rsplit('.').next().unwrap_or(item);
    if !["NULL", "TRUE", "FALSE"]
        .iter()
        .any(|word| name.eq_ignore_ascii_case(word))
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        (item, name.to_string())
    } else {
        (item, format!("__bq_anon_{index}"))
    }
}

fn scalar_alias(chars: &[char], end: usize) -> Option<String> {
    if chars.get(end) != Some(&')') {
        return None;
    }
    let mut i = end + 1;
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    let mut start = i;
    while chars
        .get(i)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    {
        i += 1;
    }
    let mut name: String = chars[start..i].iter().collect();
    if name.eq_ignore_ascii_case("AS") {
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        start = i;
        while chars
            .get(i)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
        {
            i += 1;
        }
        name = chars[start..i].iter().collect();
    }
    if name.is_empty()
        || [
            "SELECT",
            "FROM",
            "WHERE",
            "HAVING",
            "WINDOW",
            "GROUP",
            "ORDER",
            "LIMIT",
            "QUALIFY",
            "JOIN",
            "CROSS",
            "LEFT",
            "RIGHT",
            "FULL",
            "INNER",
            "UNION",
            "EXCEPT",
            "INTERSECT",
            "ON",
        ]
        .iter()
        .any(|word| name.eq_ignore_ascii_case(word))
    {
        return None;
    }
    Some(name)
}
