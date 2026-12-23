use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(super) fn render(args: &[String], safe: bool) -> Result<String, &'static str> {
    render_inner(args, safe, false)
}

pub(super) fn render_unnest(args: &[String]) -> Result<String, &'static str> {
    render_inner(args, false, true)
}

fn render_inner(args: &[String], safe: bool, unnest: bool) -> Result<String, &'static str> {
    let mut arrays = Vec::new();
    let mut mode = if unnest { "'PAD'" } else { "'STRICT'" }.to_string();
    let mut saw_mode = false;
    let mut transformation = None;
    let mut named_arguments = false;
    let mut names = Vec::new();
    for arg in args {
        if let Some((key, value)) = arg.split_once("=>") {
            if key.trim().eq_ignore_ascii_case("mode") {
                if saw_mode {
                    return Err("duplicate ARRAY_ZIP mode");
                }
                saw_mode = true;
                named_arguments = true;
                mode = value.trim().to_string();
                continue;
            }
            if key.trim().eq_ignore_ascii_case("transformation") {
                if unnest {
                    return Err("invalid UNNEST arguments");
                }
                if transformation.is_some() {
                    return Err("duplicate ARRAY_ZIP transformation");
                }
                named_arguments = true;
                transformation = Some(value.trim().to_string());
                continue;
            }
        }
        let trimmed = arg.trim();
        if trimmed.starts_with('(') {
            let chars: Vec<char> = trimmed.chars().collect();
            if let Ok((_, end)) = crate::lexer::function_args(&chars, 0)
                && chars[end..]
                    .iter()
                    .collect::<String>()
                    .trim_start()
                    .starts_with("->")
            {
                if transformation.is_some() || named_arguments {
                    return Err("duplicate or misplaced ARRAY_ZIP transformation");
                }
                transformation = Some(trimmed.to_string());
                named_arguments = true;
                continue;
            }
        }
        if named_arguments {
            return Err("ARRAY_ZIP arrays must precede mode");
        }
        let (value, name) = if let Some((value, name)) = super::clause(arg, "AS") {
            if !super::valid_struct_alias(name) {
                return Err("invalid ARRAY_ZIP field alias");
            }
            (value.trim(), name.trim().to_string())
        } else {
            (arg.trim(), format!("__bq_anon_{}", arrays.len()))
        };
        if names.iter().any(|n: &String| n.eq_ignore_ascii_case(&name)) {
            return Err("duplicate ARRAY_ZIP field alias");
        }
        names.push(name);
        arrays.push(if value.eq_ignore_ascii_case("NULL") {
            "CAST(NULL AS BIGINT[])".to_string()
        } else if value == "[]" {
            "CAST([] AS BIGINT[])".to_string()
        } else {
            value.to_string()
        });
    }
    if arrays.len() < 2 {
        return Err("ARRAY_ZIP requires at least two arrays");
    }
    if arrays.len() > 32 {
        return Err("too many ARRAY_ZIP arguments");
    }
    let vars: Vec<String> = (0..arrays.len()).map(|i| format!("__bq_zip_{i}")).collect();
    let nulls = vars
        .iter()
        .map(|v| format!("{v} IS NULL"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let lengths = vars
        .iter()
        .skip(1)
        .map(|v| {
            if unnest {
                format!("coalesce(len({v}), 0) <> coalesce(len({}), 0)", vars[0])
            } else {
                format!("len({v}) <> len({})", vars[0])
            }
        })
        .collect::<Vec<_>>()
        .join(" OR ");
    let expression = if let Some(lambda) = transformation {
        let (variables, body) = lambda
            .split_once("->")
            .ok_or("invalid ARRAY_ZIP transformation")?;
        let variables = variables
            .trim()
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .ok_or("invalid ARRAY_ZIP transformation")?;
        let variables = variables.split(',').map(str::trim).collect::<Vec<_>>();
        if variables.len() != arrays.len()
            || body.trim().is_empty()
            || variables.iter().any(|v| {
                !super::valid_struct_alias(v) || v.to_ascii_lowercase().starts_with("__bq_zip_")
            })
            || variables
                .iter()
                .enumerate()
                .any(|(i, v)| variables[..i].iter().any(|w| v.eq_ignore_ascii_case(w)))
        {
            return Err("invalid ARRAY_ZIP transformation");
        }
        let mut expression = format!("CASE WHEN true THEN {} ELSE NULL END", body.trim());
        for (i, variable) in variables.iter().enumerate().rev() {
            expression = format!(
                "list_extract(list_transform([struct_extract_at(__bq_zip_item, {})], lambda {variable}: {expression}), 1)",
                i + 1
            );
        }
        expression
    } else {
        let fields = names
            .iter()
            .enumerate()
            .map(|(i, n)| format!("{n} := struct_extract_at(__bq_zip_item, {})", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        format!("struct_pack({fields})")
    };
    let select = arrays
        .iter()
        .zip(&vars)
        .map(|(a, v)| format!("{a} AS {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let invalid_mode = if safe {
        "NULL"
    } else {
        "error('Invalid ARRAY_ZIP mode')"
    };
    let invalid_length = if unnest {
        "error('Unnested arrays under STRICT mode must have equal lengths')"
    } else if safe {
        "NULL"
    } else {
        "error('Unequal ARRAY_ZIP lengths')"
    };
    let null_check = if unnest {
        "WHEN __bq_zip_mode IS NULL THEN error('UNNEST does not allow NULL mode argument')"
            .to_string()
    } else {
        format!("WHEN __bq_zip_mode IS NULL OR {nulls} THEN NULL")
    };
    Ok(format!(
        "(SELECT CASE {null_check} WHEN __bq_zip_mode NOT IN ('STRICT', 'PAD', 'TRUNCATE') THEN {invalid_mode} WHEN __bq_zip_mode IN ('STRICT') AND ({lengths}) THEN {invalid_length} ELSE list_transform(list_zip({}, CASE __bq_zip_mode WHEN 'TRUNCATE' THEN true ELSE false END), lambda __bq_zip_item: {expression}) END FROM (SELECT {select}, {mode} AS __bq_zip_mode))",
        vars.join(", ")
    ))
}
