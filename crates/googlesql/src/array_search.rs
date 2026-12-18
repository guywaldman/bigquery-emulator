use alloc::{format, string::String};

pub(super) fn render(name: &str, args: &[String]) -> Result<String, &'static str> {
    let (array, lambda, mode) = match (name, args) {
        ("ARRAY_FIND" | "ARRAY_OFFSET", [array, lambda]) => (array, lambda, "'FIRST'"),
        ("ARRAY_FIND" | "ARRAY_OFFSET", [array, lambda, mode]) => (array, lambda, mode.as_str()),
        ("ARRAY_FIND_ALL" | "ARRAY_OFFSETS", [array, lambda]) => (array, lambda, "'FIRST'"),
        _ => return Err("invalid array search arguments"),
    };
    let (variable, predicate) = lambda
        .split_once("->")
        .ok_or("expected array search lambda")?;
    let variable = variable.trim();
    let predicate = predicate.trim();
    if variable.is_empty()
        || !variable
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        || !variable
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        || predicate.is_empty()
        || lambda.to_ascii_lowercase().contains("__bq_search_")
    {
        return Err("invalid array search lambda");
    }
    let predicate = crate::comparisons::rewrite(bytes_literals(predicate)?)?;
    let lambda = format!("lambda {variable}: CASE WHEN {predicate} THEN true ELSE false END");
    let offsets = format!(
        "list_filter(list_transform(__bq_search_value, lambda {variable}, __bq_search_index: CASE WHEN {predicate} THEN __bq_search_index - 1 ELSE NULL END), lambda __bq_search_offset: __bq_search_offset IS NOT NULL)"
    );
    match name {
        "ARRAY_FIND_ALL" => Ok(format!("list_filter({array}, {lambda})")),
        "ARRAY_OFFSETS" => Ok(format!(
            "(SELECT {offsets} FROM (SELECT {array} AS __bq_search_value))"
        )),
        "ARRAY_FIND" | "ARRAY_OFFSET" => {
            let list = if name == "ARRAY_FIND" {
                format!("list_filter(__bq_search_value, {lambda})")
            } else {
                offsets
            };
            Ok(format!(
                "(SELECT CASE WHEN __bq_search_mode IS NULL OR __bq_search_value IS NULL THEN NULL WHEN __bq_search_mode NOT IN ('FIRST', 'LAST') THEN error('Invalid array find mode') ELSE list_extract({list}, CASE __bq_search_mode WHEN 'FIRST' THEN 1 ELSE -1 END) END FROM (SELECT {array} AS __bq_search_value, {mode} AS __bq_search_mode))"
            ))
        }
        _ => Err("invalid array search function"),
    }
}

fn bytes_literals(value: &str) -> Result<String, &'static str> {
    let chars: alloc::vec::Vec<char> = value.chars().collect();
    let mut output = String::new();
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = crate::lexer::skip_quoted(&chars, i).ok_or("unterminated lambda literal")?;
            output.extend(chars[i..end].iter());
            i = end;
        } else if matches!(chars[i], 'b' | 'B')
            && matches!(chars.get(i + 1), Some('\'' | '"'))
            && (i == 0 || !chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_')
        {
            let end =
                crate::lexer::skip_quoted(&chars, i + 1).ok_or("unterminated bytes literal")?;
            output.push_str("CAST(BLOB ");
            output.extend(chars[i + 1..end].iter());
            output.push_str(" AS BLOB)");
            i = end;
        } else {
            output.push(chars[i]);
            i += 1;
        }
    }
    Ok(output)
}
