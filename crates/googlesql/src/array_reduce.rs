use crate::RewriteNames;
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

fn lambda<'a>(value: &'a str, arity: &[usize]) -> Result<(Vec<&'a str>, &'a str), &'static str> {
    let (parameters, body) = value
        .split_once("->")
        .ok_or("expected array reduce lambda")?;
    let parameters = parameters.trim();
    let parameters = parameters
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(parameters);
    let parts: Vec<_> = parameters.split(',').map(str::trim).collect();
    if !arity.contains(&parts.len())
        || parts.iter().any(|p| {
            p.is_empty()
                || !p.chars().enumerate().all(|(i, c)| {
                    c == '_' || c.is_ascii_alphabetic() || i > 0 && c.is_ascii_digit()
                })
        })
    {
        return Err("invalid array reduce lambda parameters");
    }
    if parts
        .iter()
        .enumerate()
        .any(|(i, p)| parts[..i].iter().any(|other| p.eq_ignore_ascii_case(other)))
    {
        return Err("duplicate array reduce lambda parameter");
    }
    Ok((parts, body.trim()))
}

pub(super) fn render(
    args: &[String],
    names: &mut RewriteNames<'_>,
) -> Result<String, &'static str> {
    if args.len() < 2 || args.len() > 5 {
        return Err("invalid array reduce arguments");
    }
    let (args, ignore) = match args.last().and_then(|arg| arg.split_once("=>")) {
        Some((name, value)) if name.trim().eq_ignore_ascii_case("ignore_nulls") => {
            (&args[..args.len() - 1], Some(value.trim()))
        }
        Some((name, _)) if name.contains("->") => (args, None),
        Some(_) => return Err("invalid array reduce named argument"),
        None => (args, None),
    };
    if args.len() < 2 {
        return Err("invalid array reduce arguments");
    }
    let array = &args[0];
    let (initial, reducer_index) = if args[1].contains("->") {
        (None, 1)
    } else {
        (Some(args[1].as_str()), 2)
    };
    let reducer = args
        .get(reducer_index)
        .ok_or("expected array reduce lambda")?;
    let (parameters, expression) = lambda(reducer, &[2, 3])?;
    let finish = args.get(reducer_index + 1);
    if args.len() != reducer_index + 1 + usize::from(finish.is_some()) {
        return Err("invalid array reduce arguments");
    }
    let array_name = names.get(false)?;
    let initial_name = names.get(true)?;
    let filtered_name = format!("{array_name}_filtered");
    let ignore_name = format!("{initial_name}_ignore");
    let indexed_ignore = parameters.len() == 3 && ignore.is_some();
    let reduce_array = if ignore.is_some() {
        &filtered_name
    } else {
        &array_name
    };
    let expected = if initial.is_some() {
        initial_name.clone()
    } else if indexed_ignore {
        format!("(list_extract({reduce_array}, 1)).value")
    } else {
        format!("list_extract({reduce_array}, 1)")
    };
    let result_name = format!("{initial_name}_result");
    let mut body = format!(
        "list_extract(list_transform([({expression})], lambda {result_name}: CASE WHEN can_cast_implicitly({result_name}, {expected}) AND (typeof({expected}) NOT LIKE 'STRUCT(%' OR typeof({result_name}) = typeof({expected})) THEN cast_to_type({result_name}, {expected}) ELSE error('invalid array reduce result type') END), 1)"
    );
    if let Some(initial) = initial
        && let (Some(initial_fields), Some(result_fields)) =
            (struct_fields(initial), struct_fields(expression))
        && initial_fields.len() == result_fields.len()
        && initial_fields
            .iter()
            .all(|(_, value)| !value.trim_start().starts_with("struct_pack("))
    {
        let mut fields = Vec::new();
        let mut checks = Vec::new();
        for (index, (name, _)) in initial_fields.iter().enumerate() {
            let target = format!("struct_extract_at({expected}, {})", index + 1);
            let source = format!("struct_extract_at({result_name}, {})", index + 1);
            checks.push(format!("(can_cast_implicitly({source}, {target}) AND (typeof({target}) NOT LIKE 'STRUCT(%' OR typeof({source}) = typeof({target})))"));
            fields.push(format!("{name} := cast_to_type({source}, {target})"));
        }
        body = format!(
            "list_extract(list_transform([({expression})], lambda {result_name}: CASE WHEN {} THEN struct_pack({}) ELSE error('invalid array reduce result type') END), 1)",
            checks.join(" AND "),
            fields.join(", ")
        );
    }
    let (params, body) = if indexed_ignore {
        let pair = format!("{initial_name}_pair");
        (
            format!("{}, {pair}", parameters[0]),
            format!(
                "list_extract(list_transform([{pair}.value], lambda {}: list_extract(list_transform([{pair}.position], lambda {}: {body}), 1)), 1)",
                parameters[1], parameters[2]
            ),
        )
    } else if parameters.len() == 3 {
        let index = format!("{initial_name}_index");
        (
            format!("{}, {}, {index}", parameters[0], parameters[1]),
            format!(
                "list_extract(list_transform([{index} - 1], lambda {}: {body}), 1)",
                parameters[2]
            ),
        )
    } else {
        (format!("{}, {}", parameters[0], parameters[1]), body)
    };
    let reduce = if initial.is_some() {
        format!("list_reduce({reduce_array}, lambda {params}: {body}, {initial_name})")
    } else if indexed_ignore {
        format!(
            "CASE WHEN len({reduce_array}) = 0 THEN {expected} ELSE list_reduce(list_slice({reduce_array}, 2, len({reduce_array})), lambda {params}: {body}, {expected}) END"
        )
    } else {
        format!(
            "CASE WHEN len({reduce_array}) = 0 THEN list_extract({reduce_array}, 1) ELSE list_reduce({reduce_array}, lambda {params}: {body}) END"
        )
    };
    let value = if let Some(finish) = finish {
        let (parameters, body) = lambda(finish, &[1])?;
        format!(
            "list_extract(list_transform([{reduce}], lambda {}: ({body})), 1)",
            parameters[0]
        )
    } else {
        reduce
    };
    let empty = if initial.is_none() && finish.is_some() {
        format!(" OR len({reduce_array}) = 0")
    } else {
        String::new()
    };
    let mut bindings = format!("{array} AS {array_name}");
    if let Some(initial) = initial {
        bindings.push_str(&format!(", {initial} AS {initial_name}"));
    }
    if let Some(ignore) = ignore {
        bindings.push_str(&format!(", {ignore} AS {ignore_name}"));
        let element = format!("{initial_name}_element");
        let (input, predicate, from) = if indexed_ignore {
            let items = format!("{array_name}_items");
            let index = format!("{initial_name}_position");
            (
                items.clone(),
                format!("{element}.value IS NOT NULL"),
                format!(
                    "SELECT *, list_transform({array_name}, lambda {element}, {index}: struct_pack(value := {element}, position := {index} - 1)) AS {items} FROM (SELECT {bindings})"
                ),
            )
        } else {
            (
                array_name.clone(),
                format!("{element} IS NOT NULL"),
                format!("SELECT {bindings}"),
            )
        };
        Ok(format!(
            "(SELECT CASE WHEN typeof({ignore_name}) NOT IN ('BOOLEAN', 'NULL') THEN error('ignore_nulls must be BOOL') WHEN {array_name} IS NULL OR {ignore_name} IS NULL{empty} THEN NULL ELSE {value} END FROM (SELECT *, CASE WHEN {ignore_name} THEN list_filter({input}, lambda {element}: {predicate}) ELSE {input} END AS {filtered_name} FROM ({from})))"
        ))
    } else {
        Ok(format!(
            "(SELECT CASE WHEN {array_name} IS NULL{empty} THEN NULL ELSE {value} END FROM (SELECT {bindings}))"
        ))
    }
}

fn struct_fields(value: &str) -> Option<Vec<(String, String)>> {
    let value = value.trim();
    if !value.starts_with("struct_pack(") {
        return None;
    }
    let chars: Vec<char> = value.chars().collect();
    let (fields, end) = crate::lexer::function_args(&chars, "struct_pack".len()).ok()?;
    if end != chars.len() {
        return None;
    }
    fields
        .into_iter()
        .map(|field| {
            let (name, value) = field.split_once(":=")?;
            Some((name.trim().to_string(), value.trim().to_string()))
        })
        .collect()
}
