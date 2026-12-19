use crate::{Engine, Error, Result, lex};
use serde_json::Value;

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
enum Part {
    Field(String),
    Index(u64),
    Negative(i64),
    Null,
}
impl Part {
    fn field(&self) -> &str {
        match self {
            Self::Field(v) => v,
            Self::Index(_) | Self::Negative(_) | Self::Null => "",
        }
    }
}
struct Assignment {
    path: Vec<Part>,
    value: String,
    json_depth: Option<usize>,
    path_parameters: Vec<usize>,
}

fn expression(base: &str, assignments: &[&Assignment], depth: usize) -> String {
    let mut updates = Vec::new();
    for group in assignments.chunk_by(|a, b| a.path[depth] == b.path[depth]) {
        let name = group[0].path[depth].field();
        let field = format!("{base}.{}", googlesql::ident(name));
        let value = if group[0].json_depth == Some(depth) {
            json_expression(&field, group, depth + 1)
        } else if group[0].path.len() == depth + 1 {
            format!(
                "list_extract(list_transform([({})], lambda __bq_value: CASE WHEN __bq_value IS NULL OR (can_cast_implicitly(__bq_value, {field}) AND (typeof({field}) NOT LIKE 'STRUCT(%' OR typeof(__bq_value) = typeof({field}))) THEN cast_to_type(__bq_value, {field}) ELSE ERROR('Incompatible STRUCT field value') END), 1)",
                group[0].value
            )
        } else {
            expression(&field, group, depth + 1)
        };
        updates.push(format!("{} := {value}", googlesql::ident(name)));
    }
    format!(
        "CASE WHEN {base} IS NULL THEN ERROR('Cannot set field of NULL STRUCT') ELSE struct_update({base}, {}) END",
        updates.join(", ")
    )
}

fn json_expression(base: &str, group: &[&Assignment], depth: usize) -> String {
    let mut result = base.to_owned();
    for assignment in group.iter().rev() {
        let path: Vec<Value> = assignment.path[depth..]
            .iter()
            .map(|part| match part {
                Part::Field(v) => Value::String(v.clone()),
                Part::Index(v) => Value::from(*v),
                Part::Negative(v) => Value::from(*v),
                Part::Null => Value::Null,
            })
            .collect();
        let path = serde_json::to_string(&path).unwrap().replace('\'', "''");
        let path = if assignment.path_parameters.is_empty() {
            format!("'{path}'")
        } else {
            let checks = assignment
                .path_parameters
                .iter()
                .map(|n| format!("${n} IS NULL"))
                .collect::<Vec<_>>()
                .join(" OR ");
            format!(
                "CASE WHEN {checks} THEN ERROR('Cannot SET a NULL offset of JSON') ELSE '{path}' END"
            )
        };
        result = format!(
            "CAST(NULLIF(bq_json_dml_set(COALESCE(CAST(({result}) AS VARCHAR), '__bq_sql_null__'), {path}, COALESCE(CAST(to_json(({})) AS VARCHAR), '__bq_sql_null__')), '__bq_sql_null__') AS JSON)",
            assignment.value
        );
    }
    result
}

pub(super) fn rewrite(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    original: &str,
    sql: &str,
    config: &Value,
) -> Result<Option<String>> {
    let original_tokens = lex::tokens(original, true);
    let Some(((p, d, t), _)) = lex::table_reference(&original_tokens, 1, project, default) else {
        return Ok(None);
    };
    let source_set = original_tokens
        .iter()
        .position(|t| !t.quoted && t.text.eq_ignore_ascii_case("SET"));
    let Some(source_set) = source_set else {
        return Ok(None);
    };
    let mut positional_before = Vec::new();
    if original.contains('?') {
        positional_before.reserve(original_tokens.len() + 1);
        let mut count = 0usize;
        for token in &original_tokens {
            positional_before.push(count);
            if !token.quoted && token.text == "?" {
                count += 1;
            }
        }
        positional_before.push(count);
    }
    let mut source_paths = Vec::new();
    let mut cursor = source_set + 1;
    while cursor < original_tokens.len() {
        let mut path = Vec::new();
        let mut dynamic_count = 0usize;
        let first = &original_tokens[cursor];
        if first.quoted && original.as_bytes()[first.start] != b'`' {
            return Ok(None);
        }
        path.push(Part::Field(first.text.clone()));
        cursor += 1;
        loop {
            if original_tokens
                .get(cursor)
                .is_some_and(|t| !t.quoted && t.text == ".")
            {
                let Some(field) = original_tokens.get(cursor + 1) else {
                    return Ok(None);
                };
                if field.quoted && original.as_bytes()[field.start] != b'`' {
                    return Ok(None);
                }
                path.push(Part::Field(field.text.clone()));
                cursor += 2;
            } else if original_tokens
                .get(cursor)
                .is_some_and(|t| !t.quoted && t.text == "[")
            {
                let Some(value) = original_tokens.get(cursor + 1) else {
                    return Ok(None);
                };
                let negative = if !value.quoted && value.text == "-" {
                    let Some(number) = original_tokens.get(cursor + 2) else {
                        return Ok(None);
                    };
                    let Ok(number) = format!("-{}", number.text).parse::<i64>() else {
                        return Ok(None);
                    };
                    cursor += 1;
                    Some(number)
                } else {
                    None
                };
                let parameter = if !value.quoted && value.text == "@" {
                    let Some(name) = original_tokens.get(cursor + 2) else {
                        return Ok(None);
                    };
                    let entry = config["queryParameters"]
                        .as_array()
                        .and_then(|p| {
                            p.iter()
                                .find(|v| v["name"].as_str() == Some(name.text.as_str()))
                        })
                        .ok_or_else(|| {
                            Error::InvalidQuery("Missing JSON index parameter".into())
                        })?;
                    cursor += 1;
                    Some(entry)
                } else if !value.quoted && value.text == "?" {
                    let index = positional_before[cursor + 1];
                    Some(
                        config["queryParameters"]
                            .as_array()
                            .and_then(|p| p.get(index))
                            .ok_or_else(|| {
                                Error::InvalidQuery("Missing JSON index parameter".into())
                            })?,
                    )
                } else {
                    None
                };
                if !original_tokens
                    .get(cursor + 2)
                    .is_some_and(|t| !t.quoted && t.text == "]")
                {
                    return Ok(None);
                }
                if let Some(number) = negative {
                    path.push(Part::Negative(number));
                } else if let Some(entry) = parameter {
                    let number =
                        crate::types::parameter(&entry["parameterType"], &entry["parameterValue"])?;
                    match number {
                        duckdb::types::Value::BigInt(number) if number < 0 => {
                            path.push(Part::Negative(number))
                        }
                        duckdb::types::Value::BigInt(number) => {
                            path.push(Part::Index(number as u64))
                        }
                        duckdb::types::Value::Null => path.push(Part::Null),
                        _ => {
                            return Err(Error::InvalidQuery(
                                "JSON index parameter must be INT64".into(),
                            ));
                        }
                    }
                    dynamic_count += 1;
                } else if value.quoted && matches!(original.as_bytes()[value.start], b'\'' | b'"') {
                    if original[value.start..value.end].contains('\\') {
                        return Ok(None);
                    }
                    path.push(Part::Field(value.text.clone()));
                } else if !value.quoted && value.text.eq_ignore_ascii_case("NULL") {
                    path.push(Part::Null);
                } else if !value.quoted {
                    let Ok(index) = value.text.parse::<u64>() else {
                        return Ok(None);
                    };
                    path.push(Part::Index(index));
                } else {
                    return Ok(None);
                }
                cursor += 3;
            } else {
                break;
            }
            if path.len() > 50 {
                return Err(Error::InvalidQuery("Update path too deep".into()));
            }
        }
        if !original_tokens.get(cursor).is_some_and(|t| t.text == "=") {
            return Ok(None);
        }
        source_paths.push((path, dynamic_count));
        if source_paths.len() > 128 {
            return Err(Error::InvalidQuery("Too many field assignments".into()));
        }
        cursor += 1;
        let mut level = 0usize;
        while let Some(token) = original_tokens.get(cursor) {
            if !token.quoted {
                match token.text.as_str() {
                    "(" | "[" => level += 1,
                    ")" | "]" => level = level.saturating_sub(1),
                    "," if level == 0 => {
                        cursor += 1;
                        break;
                    }
                    ";" if level == 0 => {
                        cursor = original_tokens.len();
                        break;
                    }
                    _ if level == 0
                        && (token.text.eq_ignore_ascii_case("WHERE")
                            || token.text.eq_ignore_ascii_case("FROM")) =>
                    {
                        cursor = original_tokens.len();
                        break;
                    }
                    _ => {}
                }
            }
            cursor += 1;
        }
    }
    let tokens = lex::tokens(sql, false);
    if !tokens
        .first()
        .is_some_and(|t| t.text.eq_ignore_ascii_case("UPDATE"))
    {
        return Ok(None);
    }
    let next = 1;
    let Some(set) = tokens
        .iter()
        .enumerate()
        .skip(next)
        .find(|(_, t)| !t.quoted && t.text.eq_ignore_ascii_case("SET"))
        .map(|(i, _)| i)
    else {
        return Ok(None);
    };
    let mut ends = Vec::new();
    let mut level = 0usize;
    let mut end = tokens.len();
    for (i, token) in tokens.iter().enumerate().skip(set + 1) {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => level += 1,
            ")" | "]" => level = level.saturating_sub(1),
            "," if level == 0 => ends.push(i),
            _ if level == 0
                && (token.text.eq_ignore_ascii_case("WHERE")
                    || token.text.eq_ignore_ascii_case("FROM")
                    || token.text == ";") =>
            {
                end = i;
                break;
            }
            _ => {}
        }
    }
    ends.push(end);
    let mut start = set + 1;
    let mut assignments = Vec::new();
    for boundary in ends {
        if start >= boundary {
            return Ok(None);
        }
        let Some(eq) = (start..boundary).find(|&i| tokens[i].text == "=") else {
            return Ok(None);
        };
        let Some((path, dynamic_count)) = source_paths.get(assignments.len()).cloned() else {
            return Err(Error::InvalidQuery("Invalid update assignments".into()));
        };
        let value_end = tokens.get(boundary).map_or(sql.len(), |t| t.start);
        let value = sql[tokens[eq].end..value_end].trim();
        if value.is_empty() {
            return Ok(None);
        }
        let path_parameters: Vec<usize> = tokens[start..eq]
            .windows(2)
            .filter_map(|pair| {
                if !pair[0].quoted && pair[0].text == "$" && !pair[1].quoted {
                    pair[1].text.parse().ok()
                } else {
                    None
                }
            })
            .collect();
        if path_parameters.len() != dynamic_count {
            return Err(Error::InvalidQuery("Invalid JSON index parameters".into()));
        }
        assignments.push(Assignment {
            path: path.clone(),
            json_depth: None,
            path_parameters,
            value: if path.len() > 1 && value.eq_ignore_ascii_case("DEFAULT") {
                "NULL".into()
            } else {
                value.into()
            },
        });
        start = boundary + 1;
    }
    if assignments.len() != source_paths.len() {
        return Err(Error::InvalidQuery("Invalid update assignments".into()));
    }
    if assignments.iter().all(|a| a.path.len() == 1) {
        return Ok(None);
    }
    if assignments.len() > 128 {
        return Err(Error::InvalidQuery("Too many field assignments".into()));
    }
    let resource = engine.get_table(p, d, t)?;
    let fields = resource["schema"]["fields"]
        .as_array()
        .ok_or_else(|| Error::InvalidQuery("Table has no schema".into()))?;
    for assignment in &mut assignments {
        let mut current: &[Value] = fields;
        let path_len = assignment.path.len();
        for (depth, part) in assignment.path.iter_mut().enumerate() {
            let Part::Field(part) = part else {
                return Err(Error::InvalidQuery(
                    "Array update paths are unsupported".into(),
                ));
            };
            let field = current
                .iter()
                .find(|f| {
                    f["name"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(part))
                })
                .ok_or_else(|| Error::InvalidQuery("Unknown STRUCT field".into()))?;
            *part = field["name"].as_str().unwrap_or_default().to_owned();
            if depth + 1 < path_len && field["mode"].as_str() == Some("REPEATED") {
                return Err(Error::InvalidQuery(
                    "Array update paths are unsupported".into(),
                ));
            }
            if depth + 1 < path_len
                && field["type"]
                    .as_str()
                    .is_some_and(|t| t.eq_ignore_ascii_case("JSON"))
            {
                assignment.json_depth = Some(depth);
                break;
            }
            if depth + 1 < path_len {
                current = field["fields"]
                    .as_array()
                    .map(Vec::as_slice)
                    .ok_or_else(|| Error::InvalidQuery("Expected STRUCT field".into()))?;
            }
        }
    }
    assignments.sort_by(|a, b| a.path.cmp(&b.path));
    for pair in assignments.windows(2) {
        if pair[1].path.starts_with(&pair[0].path) {
            return Err(Error::InvalidQuery("Overlapping update targets".into()));
        }
    }
    let refs: Vec<&Assignment> = assignments.iter().collect();
    let rewritten: Vec<String> = refs
        .chunk_by(|a, b| a.path[0] == b.path[0])
        .map(|group| {
            let name = googlesql::ident(group[0].path[0].field());
            if group[0].path.len() == 1 {
                format!("{name} = {}", group[0].value)
            } else if group[0].json_depth == Some(0) {
                format!("{name} = {}", json_expression(&name, group, 1))
            } else {
                format!("{name} = {}", expression(&name, group, 1))
            }
        })
        .collect();
    let end_offset = tokens.get(end).map_or(sql.len(), |t| t.start);
    Ok(Some(format!(
        "{} {} {}",
        &sql[..tokens[set].end],
        rewritten.join(", "),
        &sql[end_offset..]
    )))
}
