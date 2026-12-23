use crate::{Engine, Error, Result, lex};
use bigquerysql::ast::{
    AssignmentOp, ColumnAttribute, ColumnSchema, ColumnSchemaKind, CreateScope, DropMode, Expr,
    SchemaObjectKind, StatementKind, TableElement,
};
use serde_json::{Value, json};

fn invalid() -> Error {
    Error::InvalidQuery("invalid or unsupported external table statement".into())
}

fn unique(fields: &[Value]) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    if fields.is_empty()
        || fields.iter().any(|field| {
            field["name"]
                .as_str()
                .is_none_or(|name| name.is_empty() || !seen.insert(name.to_ascii_lowercase()))
        })
    {
        return Err(invalid());
    }
    Ok(())
}

fn field(name: &str, schema: &ColumnSchema, depth: usize) -> Result<Value> {
    if depth > 32
        || schema.parameters.is_some()
        || schema.collate.is_some()
        || schema.info.is_some()
        || schema.options.is_some()
    {
        return Err(invalid());
    }
    let required = match schema.attributes.as_ref() {
        None => false,
        Some(list)
            if list.attributes.len() == 1
                && matches!(list.attributes[0], ColumnAttribute::NotNull(_)) =>
        {
            true
        }
        _ => return Err(invalid()),
    };
    let mut result = match &schema.kind {
        ColumnSchemaKind::Simple(path) if path.names.len() == 1 => {
            let kind = path.names[0].name.to_ascii_uppercase();
            let kind = match kind.as_str() {
                "INT64" => "INTEGER",
                "FLOAT64" => "FLOAT",
                "BOOL" => "BOOLEAN",
                "DECIMAL" => "NUMERIC",
                "BIGDECIMAL" => "BIGNUMERIC",
                other => other,
            };
            json!({"name":name,"type":kind})
        }
        ColumnSchemaKind::Struct(fields) => {
            let fields = fields
                .iter()
                .map(|f| {
                    field(
                        f.name
                            .as_ref()
                            .map(|n| n.name.as_str())
                            .ok_or_else(invalid)?,
                        &f.schema,
                        depth + 1,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            unique(&fields)?;
            json!({"name":name,"type":"RECORD","fields":fields})
        }
        ColumnSchemaKind::Array(element) => {
            if required || matches!(element.kind, ColumnSchemaKind::Array(_)) {
                return Err(invalid());
            }
            let mut result = field(name, element, depth + 1)?;
            result["mode"] = json!("REPEATED");
            return Ok(result);
        }
        _ => return Err(invalid()),
    };
    result["mode"] = json!(if required { "REQUIRED" } else { "NULLABLE" });
    Ok(result)
}

fn options(list: &bigquerysql::ast::OptionsList) -> Result<Value> {
    let mut config = json!({});
    let mut seen = std::collections::HashSet::new();
    for entry in &list.entries {
        let name = entry.name.name.to_ascii_lowercase();
        if entry.op != AssignmentOp::Assign || !seen.insert(name.clone()) {
            return Err(invalid());
        }
        match (name.as_str(), &entry.value) {
            ("format", Expr::StringLiteral { value, .. }) => {
                let value = value.to_ascii_uppercase();
                config["sourceFormat"] = json!(match value.as_str() {
                    "JSON" => "NEWLINE_DELIMITED_JSON",
                    "CSV" | "NEWLINE_DELIMITED_JSON" | "AVRO" | "PARQUET" => value.as_str(),
                    _ => return Err(invalid()),
                });
            }
            (
                "uris",
                Expr::ArrayConstructor {
                    ty: None, elements, ..
                },
            ) => {
                config["sourceUris"] = json!(
                    elements
                        .iter()
                        .map(|value| match value {
                            Expr::StringLiteral { value, .. } => Ok(value.clone()),
                            _ => Err(invalid()),
                        })
                        .collect::<Result<Vec<_>>>()?
                );
            }
            ("skip_leading_rows", Expr::IntLiteral { text, .. }) => {
                config["csvOptions"]["skipLeadingRows"] =
                    json!(text.parse::<u64>().map_err(|_| invalid())?)
            }
            ("field_delimiter", Expr::StringLiteral { value, .. })
                if value.len() == 1 && value.is_ascii() =>
            {
                config["csvOptions"]["fieldDelimiter"] = json!(value)
            }
            ("quote", Expr::StringLiteral { value, .. })
                if value.len() <= 1 && value.is_ascii() =>
            {
                config["csvOptions"]["quote"] = json!(value)
            }
            ("allow_quoted_newlines", Expr::BoolLiteral { value, .. }) => {
                config["csvOptions"]["allowQuotedNewlines"] = json!(value)
            }
            ("allow_jagged_rows", Expr::BoolLiteral { value, .. }) => {
                config["csvOptions"]["allowJaggedRows"] = json!(value)
            }
            ("ignore_unknown_values", Expr::BoolLiteral { value, .. }) => {
                config["ignoreUnknownValues"] = json!(value)
            }
            ("autodetect", Expr::BoolLiteral { value: false, .. }) => {
                config["autodetect"] = json!(false)
            }
            _ => return Err(invalid()),
        }
    }
    if (!config["csvOptions"].is_null() || !config["ignoreUnknownValues"].is_null())
        && config["sourceFormat"] != "CSV"
    {
        return Err(invalid());
    }
    crate::catalog::validate_external_config(&config)?;
    Ok(config)
}

pub(super) fn execute(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    sql: &str,
    tokens: &[lex::Token],
) -> Result<bool> {
    let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| t.keyword(word));
    let mut i = 1;
    if is(0, "CREATE") && is(i, "OR") && is(i + 1, "REPLACE") {
        i += 2;
    }
    if !(is(0, "CREATE") || is(0, "DROP")) || !is(i, "EXTERNAL") || !is(i + 1, "TABLE") {
        return Ok(false);
    }
    let statement =
        crate::frontend::on_parser_stack(|| bigquerysql::parse(sql)).map_err(|_| invalid())?;
    match statement.kind {
        StatementKind::CreateExternalTable(table) => {
            if table.scope != CreateScope::Default
                || table.like_path.is_some()
                || table.collate.is_some()
                || table.with_partition_columns.is_some()
                || table.with_connection.is_some()
                || table.is_or_replace && table.is_if_not_exists
            {
                return Err(invalid());
            }
            let fields = table
                .elements
                .as_ref()
                .ok_or_else(|| Error::InvalidQuery("external table schema is required".into()))?
                .elements
                .iter()
                .map(|element| match element {
                    TableElement::Column(column) => field(&column.name.name, &column.schema, 0),
                    _ => Err(invalid()),
                })
                .collect::<Result<Vec<_>>>()?;
            unique(&fields)?;
            let config = options(&table.options)?;
            let path = lex::tokens(table.name.span.text(sql), true);
            let ((p, d, t), end) = lex::table_reference(&path, 0, project, default)
                .filter(|(_, end)| *end == path.len())
                .ok_or_else(invalid)?;
            let _ = end;
            let resource = json!({"tableReference":{"tableId":t},"schema":{"fields":fields},"externalDataConfiguration":config});
            match engine.get_table(p, d, t) {
                Ok(_) if table.is_if_not_exists => {}
                Ok(current) if table.is_or_replace && current["type"] == "EXTERNAL" => {
                    engine.update_table_conditional(
                        p,
                        d,
                        t,
                        resource,
                        true,
                        current["etag"].as_str(),
                    )?;
                }
                Ok(_) => return Err(Error::Conflict("Table already exists".into())),
                Err(Error::NotFound(_)) => match engine.create_table(p, d, resource) {
                    Err(Error::Conflict(_)) if table.is_if_not_exists => {}
                    result => {
                        result?;
                    }
                },
                Err(error) => return Err(error),
            }
        }
        StatementKind::Drop(drop)
            if drop.object_kind == SchemaObjectKind::ExternalTable
                && drop.drop_mode == DropMode::Unspecified =>
        {
            let path = lex::tokens(drop.name.span.text(sql), true);
            let ((p, d, t), _) = lex::table_reference(&path, 0, project, default)
                .filter(|(_, end)| *end == path.len())
                .ok_or_else(invalid)?;
            match engine.get_table(p, d, t) {
                Ok(table) if table["type"] == "EXTERNAL" => {
                    let actual = table["tableReference"]["tableId"]
                        .as_str()
                        .ok_or_else(invalid)?;
                    let _mutation = engine.history_table_mutation(p, d, actual)?;
                    let db = engine.lock()?;
                    if db.execute("DELETE FROM bq_empty_tables WHERE project=? AND dataset=? AND name=? AND json_extract_string(resource, '$.type')='EXTERNAL'", duckdb::params![p, d, actual])? != 1 {
                        return Err(Error::InvalidQuery("external table changed during deletion".into()));
                    }
                }
                Err(Error::NotFound(_)) if drop.is_if_exists => {}
                Err(error) => return Err(error),
                _ => return Err(Error::InvalidQuery("table is not external".into())),
            }
        }
        _ => return Err(invalid()),
    }
    Ok(true)
}
