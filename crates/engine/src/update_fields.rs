use crate::{Engine, Error, Result, lex};
use serde_json::Value;

struct Assignment {
    path: Vec<String>,
    value: String,
    json_root: bool,
}

fn expression(base: &str, assignments: &[&Assignment], depth: usize) -> String {
    let mut updates = Vec::new();
    for group in assignments.chunk_by(|a, b| a.path[depth] == b.path[depth]) {
        let name = &group[0].path[depth];
        let field = format!("{base}.{}", googlesql::ident(name));
        let value = if group[0].path.len() == depth + 1 {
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

pub(super) fn rewrite(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    original: &str,
    sql: &str,
) -> Result<Option<String>> {
    let original_tokens = lex::tokens(original, true);
    let Some(((p, d, t), _)) = lex::table_reference(&original_tokens, 1, project, default) else {
        return Ok(None);
    };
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
        let lhs = &tokens[start..eq];
        if lhs.is_empty()
            || lhs.len() > 99
            || lhs.len().is_multiple_of(2)
            || lhs.iter().enumerate().any(|(i, t)| {
                if i % 2 == 1 {
                    t.text != "."
                } else {
                    !t.quoted
                        && !t
                            .text
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_alphabetic() || c == '_')
                }
            })
        {
            return Ok(None);
        }
        let value_end = tokens.get(boundary).map_or(sql.len(), |t| t.start);
        let value = sql[tokens[eq].end..value_end].trim();
        if value.is_empty() {
            return Ok(None);
        }
        assignments.push(Assignment {
            path: lhs.iter().step_by(2).map(|t| t.text.clone()).collect(),
            json_root: false,
            value: if lhs.len() > 1 && value.eq_ignore_ascii_case("DEFAULT") {
                "NULL".into()
            } else {
                value.into()
            },
        });
        start = boundary + 1;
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
            if depth == 0
                && path_len > 1
                && field["type"]
                    .as_str()
                    .is_some_and(|t| t.eq_ignore_ascii_case("JSON"))
            {
                assignment.json_root = true;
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
            let name = googlesql::ident(&group[0].path[0]);
            if group[0].path.len() == 1 {
                format!("{name} = {}", group[0].value)
            } else if group[0].json_root {
                let mut result = name.clone();
                for assignment in group {
                    let path = serde_json::to_string(&assignment.path[1..]).unwrap().replace('\'', "''");
                    result = format!("CAST(NULLIF(bq_json_dml_set(COALESCE(CAST(({result}) AS VARCHAR), '__bq_sql_null__'), '{path}', COALESCE(CAST(to_json(({})) AS VARCHAR), '__bq_sql_null__')), '__bq_sql_null__') AS JSON)", assignment.value);
                }
                format!("{name} = {result}")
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
