use alloc::{format, string::String};

pub(super) fn render(name: &str, args: &[String]) -> Result<String, &'static str> {
    let (array, lambda, mode) = match (name, args) {
        ("ARRAY_FIND" | "ARRAY_OFFSET", [array, lambda]) => (array, lambda, "'FIRST'"),
        ("ARRAY_FIND" | "ARRAY_OFFSET", [array, lambda, mode]) => (array, lambda, mode.as_str()),
        ("ARRAY_FIND_ALL" | "ARRAY_OFFSETS", [array, lambda]) => (array, lambda, "'FIRST'"),
        _ => return Err("invalid array search arguments"),
    };
    let is_lambda = lambda.split_once("->").is_some_and(|(variable, _)| {
        let variable = variable.trim();
        variable
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && variable
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
    });
    if !is_lambda {
        let collated = crate::functions::unwrap_collation(lambda);
        let predicate = if collated.is_some() {
            "bq_internal.`eq`(bq_collation_key(__bq_search_item, __bq_search_spec), __bq_search_key) IS TRUE"
        } else {
            "bq_internal.`eq`(__bq_search_item, __bq_search_needle) IS TRUE"
        };
        let matching =
            format!("list_filter(__bq_search_value, lambda __bq_search_item: {predicate})");
        let offsets = format!(
            "list_filter(list_transform(__bq_search_value, lambda __bq_search_item, __bq_search_index: CASE WHEN {predicate} THEN __bq_search_index - 1 ELSE NULL END), lambda __bq_search_offset: __bq_search_offset IS NOT NULL)"
        );
        let result = match name {
            "ARRAY_FIND_ALL" => matching,
            "ARRAY_OFFSETS" => offsets,
            "ARRAY_FIND" | "ARRAY_OFFSET" => {
                let selected = if name == "ARRAY_FIND" {
                    matching
                } else {
                    offsets
                };
                format!(
                    "list_extract({selected}, CASE __bq_search_mode WHEN 'FIRST' THEN 1 ELSE -1 END)"
                )
            }
            _ => return Err("invalid array search function"),
        };
        let source = if let Some((needle, spec)) = collated {
            format!(
                "SELECT *, bq_collation_key(__bq_search_needle, __bq_search_spec) AS __bq_search_key FROM (SELECT {array} AS __bq_search_value, {needle} AS __bq_search_needle, {spec} AS __bq_search_spec, {mode} AS __bq_search_mode)"
            )
        } else {
            format!(
                "SELECT {array} AS __bq_search_value, {lambda} AS __bq_search_needle, {mode} AS __bq_search_mode"
            )
        };
        return Ok(format!(
            "(SELECT CASE WHEN __bq_search_value IS NULL OR __bq_search_needle IS NULL OR __bq_search_mode IS NULL THEN NULL WHEN __bq_search_mode NOT IN ('FIRST', 'LAST') THEN error('Invalid array find mode') ELSE {result} END FROM ({source}))"
        ));
    }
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
    let predicate = bytes_literals(predicate)?;
    let predicate = crate::comparisons::lower_lambda_between(&predicate, variable)
        .map_or_else(|| crate::comparisons::rewrite(predicate), Ok)?;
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
