use super::*;
use bigquerysql::ast::{Expr, MergeActionKind, StatementKind, UpdateItemList, UpdateItemValue};

fn row_spans(tokens: &[lex::Token], span: bigquerysql::Span) -> Vec<bigquerysql::Span> {
    let mut result = Vec::new();
    let mut depth = 0;
    let mut start = None;
    let mut type_depth = 0;
    let mut previous = None;
    for token in tokens
        .iter()
        .filter(|t| t.start >= span.start && t.end <= span.end)
    {
        if !token.quoted && token.text == "(" && start.is_none() {
            start = Some(token.end);
            continue;
        }
        if !token.quoted
            && token.text == "<"
            && previous.is_some_and(|p: &lex::Token| {
                ["STRUCT", "ARRAY", "RANGE"]
                    .iter()
                    .any(|word| p.keyword(word))
            })
        {
            type_depth += 1;
        } else if !token.quoted && token.text == ">" && type_depth > 0 {
            type_depth -= 1;
        } else if !token.quoted
            && (token.text == "," || token.text == ")")
            && depth == 0
            && type_depth == 0
        {
            if let Some(begin) = start {
                result.push(bigquerysql::Span::new(begin, token.start));
            }
            if token.text == ")" {
                break;
            }
            start = Some(token.end);
        } else if !token.quoted && matches!(token.text.as_str(), "(" | "[") {
            depth += 1;
        } else if !token.quoted && matches!(token.text.as_str(), ")" | "]") {
            depth -= 1;
        }
        previous = Some(token);
    }
    result
}

pub(super) fn mark(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    sql: &str,
) -> Result<Option<(String, String, Vec<Value>)>> {
    let tokens = lex::tokens(sql, true);
    let merge = tokens.first().is_some_and(|t| t.keyword("MERGE"));
    let start = if merge && tokens.get(1).is_some_and(|t| t.keyword("INTO")) {
        2
    } else {
        1
    };
    let Some(((p, d, t), _)) = lex::table_reference(&tokens, start, project, default) else {
        return Ok(None);
    };
    let table = match engine.get_table(p, d, t) {
        Ok(table) => table,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let Some(fields) = table["schema"]["fields"].as_array() else {
        return Ok(None);
    };
    mark_fields(sql, fields)
}

pub(super) fn mark_fields(
    sql: &str,
    fields: &[Value],
) -> Result<Option<(String, String, Vec<Value>)>> {
    let tokens = lex::tokens(sql, true);
    let Ok(statement) = frontend::on_parser_stack(|| bigquerysql::parse(sql)) else {
        return Ok(None);
    };
    let mut edits: Vec<(bigquerysql::Span, Value)> = Vec::new();
    let mut update = |items: &UpdateItemList, alias: Option<&str>| {
        for item in &items.items {
            let UpdateItemValue::SetValue(set) = &item.value else {
                continue;
            };
            if matches!(set.value, Expr::DefaultLiteral { .. }) {
                continue;
            }
            let Expr::Path(path) = &set.target else {
                continue;
            };
            let name = match path.names.as_slice() {
                [name] => name.as_str(),
                [qualifier, name]
                    if alias.is_some_and(|a| a.eq_ignore_ascii_case(qualifier.as_str())) =>
                {
                    name.as_str()
                }
                _ => continue,
            };
            if let Some(field) = fields.iter().find(|f| {
                f["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
                    && matches!(f["type"].as_str(), Some("RECORD" | "STRUCT"))
            }) {
                if let Some(eq) = tokens
                    .iter()
                    .find(|t| t.start >= path.span.end && t.end <= set.span.end && t.keyword("="))
                {
                    edits.push((bigquerysql::Span::new(eq.end, set.span.end), field.clone()));
                }
            }
        }
    };
    match &statement.kind {
        StatementKind::Update(stmt) => {
            update(&stmt.items, stmt.alias.as_ref().map(|a| a.name.as_str()))
        }
        StatementKind::Merge(stmt) => {
            for clause in &stmt.when_clauses.clauses {
                match &clause.action.kind {
                    MergeActionKind::Update(items) => {
                        update(items, stmt.alias.as_ref().map(|a| a.name.as_str()))
                    }
                    _ => {}
                }
            }
            for clause in &stmt.when_clauses.clauses {
                if let MergeActionKind::Insert { columns, row } = &clause.action.kind {
                    let selected: Vec<_> = if let Some(columns) = columns {
                        columns
                            .names
                            .iter()
                            .map(|name| {
                                fields.iter().find(|f| {
                                    f["name"]
                                        .as_str()
                                        .is_some_and(|n| n.eq_ignore_ascii_case(name.as_str()))
                                })
                            })
                            .collect()
                    } else {
                        fields.iter().map(Some).collect()
                    };
                    for ((field, span), value) in selected
                        .into_iter()
                        .zip(row_spans(&tokens, row.span))
                        .zip(&row.values)
                    {
                        if matches!(value, Expr::DefaultLiteral { .. }) {
                            continue;
                        }
                        if let Some(field) = field
                            && matches!(field["type"].as_str(), Some("RECORD" | "STRUCT"))
                        {
                            edits.push((span, field.clone()));
                        }
                    }
                }
            }
        }
        _ => return Ok(None),
    }
    if edits.is_empty() {
        return Ok(None);
    }
    edits.sort_by_key(|(span, _)| span.start);
    let mut prefix = "__bq_positional_dml_".to_owned();
    while sql.to_ascii_lowercase().contains(&prefix) {
        prefix.push('_');
    }
    let mut marked = sql.to_owned();
    for (index, (span, _)) in edits.iter().enumerate().rev() {
        marked.replace_range(
            span.start..span.end,
            &format!("{prefix}{index}({}\n)", &sql[span.start..span.end]),
        );
    }
    Ok(Some((
        marked,
        prefix,
        edits.into_iter().map(|(_, field)| field).collect(),
    )))
}

pub(super) fn lower(sql: &str, prefix: &str, fields: &[Value]) -> Result<String> {
    let tokens = lex::tokens(sql, false);
    let mut edits = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let Some(number) = token
            .text
            .to_ascii_lowercase()
            .strip_prefix(prefix)
            .and_then(|n| n.parse::<usize>().ok())
        else {
            continue;
        };
        let field = fields
            .get(number)
            .ok_or_else(|| Error::InvalidQuery("Invalid record assignment".into()))?;
        let open = index + 1;
        let close = lex::closing_parenthesis(&tokens, open)
            .ok_or_else(|| Error::InvalidQuery("Invalid record assignment".into()))?;
        let value = &sql[tokens[open].end..tokens[close].start];
        let expression = positional_expression(field, value)?;
        edits.push((token.start, tokens[close].end, expression));
    }
    if edits.len() != fields.len() {
        return Err(Error::InvalidQuery("Invalid record assignment".into()));
    }
    let mut result = sql.to_owned();
    for (start, end, value) in edits.into_iter().rev() {
        result.replace_range(start..end, &value);
    }
    Ok(result)
}

pub(super) fn positional_expression(field: &Value, value: &str) -> Result<String> {
    let positional = types::positional_sql_type(field)?;
    let compatible = types::positional_compatible_sql_type(field)?;
    let target = types::sql_type(field)?;
    let mut valid = format!("can_cast_implicitly(__bq_value, CAST(NULL AS {positional}))");
    if compatible != positional {
        valid.push_str(&format!(
            " OR can_cast_implicitly(__bq_value, CAST(NULL AS {compatible}))"
        ));
    }
    Ok(format!(
        "list_extract(list_transform([({value}\n)], lambda __bq_value: CASE WHEN __bq_value IS NULL THEN CAST(NULL AS {target}) WHEN {valid} THEN CAST(CAST(__bq_value AS {positional}) AS {target}) ELSE ERROR('Incompatible STRUCT field value') END), 1)"
    ))
}
