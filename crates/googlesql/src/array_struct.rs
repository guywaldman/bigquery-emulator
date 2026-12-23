use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

fn fields(value: &str) -> Result<Option<Vec<(String, String)>>, &'static str> {
    let value = value.trim();
    let tuple = value.starts_with('(');
    let body = if tuple {
        value
    } else if value
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("STRUCT"))
    {
        value[6..].trim_start()
    } else {
        return Ok(None);
    };
    let chars: Vec<char> = body.chars().collect();
    if chars.first() != Some(&'(') {
        return Ok(None);
    }
    let (items, end) = crate::function_args(&chars, 0)?;
    if end != chars.len() || items.is_empty() || (tuple && items.len() < 2) {
        return Ok(None);
    }
    let mut result = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let (expr, name) = if let Some((expr, name)) = crate::clause(item, "AS") {
            if !crate::valid_struct_alias(name) {
                return Err("invalid STRUCT field name");
            }
            (expr, name.to_string())
        } else {
            let expr = item.trim();
            let named = expr
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && expr.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !["NULL", "TRUE", "FALSE"]
                    .iter()
                    .any(|word| expr.eq_ignore_ascii_case(word));
            (
                expr,
                if named {
                    expr.to_string()
                } else {
                    format!("__bq_anon_{index}")
                },
            )
        };
        result.push((name, expr.to_string()));
    }
    for i in 0..result.len() {
        if result
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case(&result[i].0))
            .count()
            > 1
        {
            return Ok(None);
        }
    }
    Ok(Some(result))
}

fn nested_arrays(values: &[String], depth: usize) -> Result<Option<Vec<String>>, &'static str> {
    let mut items = Vec::new();
    let mut lengths = Vec::with_capacity(values.len());
    for value in values {
        crate::cancellation::check()?;
        let value = value.trim();
        if value.eq_ignore_ascii_case("NULL") {
            lengths.push(None);
            continue;
        }
        let chars: Vec<char> = value.chars().collect();
        if chars.first() == Some(&'[') {
            let (inner, end) = crate::function_args(&chars, 0)?;
            if end != chars.len() {
                return Ok(None);
            }
            lengths.push(Some(inner.len()));
            items.extend(inner);
            continue;
        }
        if value
            .get(..4)
            .is_some_and(|s| s.eq_ignore_ascii_case("CAST"))
            && chars.get(4) == Some(&'(')
            && let Ok((args, end)) = crate::function_args(&chars, 4)
            && end == chars.len()
            && args.len() == 1
            && let Some((expr, typ)) = crate::clause(&args[0], "AS")
            && expr.trim().eq_ignore_ascii_case("NULL")
            && typ
                .trim()
                .get(..6)
                .is_some_and(|s| s.eq_ignore_ascii_case("ARRAY<"))
        {
            lengths.push(None);
            continue;
        }
        return Ok(None);
    }
    let Some(normalized) = normalize(&items, depth + 1)? else {
        return Ok(None);
    };
    let mut offset = 0;
    let mut result = Vec::with_capacity(values.len());
    for (value, len) in values.iter().zip(lengths) {
        if let Some(len) = len {
            result.push(format!("[{}]", normalized[offset..offset + len].join(", ")));
            offset += len;
        } else {
            result.push(crate::rewrite_functions(value, depth + 1)?);
        }
    }
    Ok(Some(result))
}

fn typed_null_struct_fields(value: &str) -> Option<Vec<String>> {
    let value = value.trim();
    if !value.get(..4)?.eq_ignore_ascii_case("CAST") {
        return None;
    }
    let chars: Vec<char> = value.chars().collect();
    if chars.get(4) != Some(&'(') {
        return None;
    }
    let (args, end) = crate::function_args(&chars, 4).ok()?;
    if end != chars.len() || args.len() != 1 {
        return None;
    }
    let (value, typ) = crate::clause(&args[0], "AS")?;
    let typ = typ.trim();
    if !value.trim().eq_ignore_ascii_case("NULL") || !typ.get(..7)?.eq_ignore_ascii_case("STRUCT<")
    {
        return None;
    }
    let inner = typ.get(7..)?.strip_suffix('>')?;
    Some(
        crate::struct_type_fields(inner, 0)
            .ok()?
            .into_iter()
            .map(|(name, _)| name)
            .collect(),
    )
}

pub(super) fn normalize(
    items: &[String],
    depth: usize,
) -> Result<Option<Vec<String>>, &'static str> {
    crate::cancellation::check()?;
    if depth > 32 {
        return Err("struct array nesting limit exceeded");
    }
    let mut parsed = Vec::with_capacity(items.len());
    let mut typed_null_names = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if index % 256 == 0 {
            crate::cancellation::check()?;
        }
        if item.trim().eq_ignore_ascii_case("NULL") {
            parsed.push(None);
        } else if let Some(names) = typed_null_struct_fields(item) {
            typed_null_names.push(names);
            parsed.push(None);
        } else if let Some(value) = fields(item)? {
            parsed.push(Some(value));
        } else {
            return Ok(None);
        }
    }
    let Some(first) = parsed.iter().flatten().next() else {
        return Ok(None);
    };
    let names: Vec<String> = first.iter().map(|(name, _)| name.clone()).collect();
    if typed_null_names.iter().any(|typed| {
        typed.len() != names.len()
            || typed
                .iter()
                .zip(&names)
                .any(|(a, b)| !a.eq_ignore_ascii_case(b))
    }) {
        return Ok(None);
    }
    if parsed.iter().flatten().any(|row| row.len() != names.len()) {
        return Err("struct array field count mismatch");
    }
    let mut nested = Vec::with_capacity(names.len());
    for index in 0..names.len() {
        let values: Vec<String> = parsed
            .iter()
            .map(|row| {
                row.as_ref()
                    .map_or("NULL".to_string(), |row| row[index].1.clone())
            })
            .collect();
        nested.push(match normalize(&values, depth + 1)? {
            Some(value) => Some(value),
            None => nested_arrays(&values, depth + 1)?,
        });
    }
    let mut output = Vec::with_capacity(items.len());
    for (row_index, row) in parsed.iter().enumerate() {
        let Some(row) = row else {
            output.push(crate::rewrite_functions(&items[row_index], depth + 1)?);
            continue;
        };
        let mut values = Vec::with_capacity(row.len());
        for (index, name) in names.iter().enumerate() {
            let expr = if let Some(values) = &nested[index] {
                values[row_index].clone()
            } else {
                crate::rewrite_functions(&row[index].1, depth + 1)?
            };
            values.push(format!("{name} := {expr}"));
        }
        output.push(format!("struct_pack({})", values.join(", ")));
    }
    Ok(Some(output))
}
