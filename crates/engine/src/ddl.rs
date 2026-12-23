use super::*;

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}

fn integer_type(typ: &str) -> bool {
    ["BIGINT", "INTEGER", "SMALLINT", "TINYINT"]
        .iter()
        .any(|t| typ.eq_ignore_ascii_case(t))
}

fn identifier(s: &str) -> Result<&str> {
    let s = s.trim().trim_matches('`');
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Err(invalid("invalid column name"));
    }
    Ok(s)
}

fn table_options(options: &bigquerysql::ast::OptionsList) -> Result<Value> {
    use bigquerysql::ast::{AssignmentOp, Expr};
    let mut patch = json!({});
    for entry in &options.entries {
        if !entry.name.as_str().eq_ignore_ascii_case("description")
            || entry.op != AssignmentOp::Assign
            || patch.get("description").is_some()
        {
            return Err(invalid("unsupported table option"));
        }
        patch["description"] = match &entry.value {
            Expr::StringLiteral { value, .. } => json!(value),
            Expr::NullLiteral { .. } => Value::Null,
            _ => return Err(invalid("invalid table description")),
        };
    }
    Ok(patch)
}

fn partition_metadata<'a>(
    resource: &mut Value,
    partition: Option<&'a str>,
    keys: &mut Vec<String>,
) -> Result<Option<(&'a str, &'static str)>> {
    let mut partition_type = None;
    if let Some(expr) = partition {
        let expr = expr.trim();
        let (func, args) = if let Some((func, args)) = expr.split_once('(') {
            (
                func.trim().to_ascii_uppercase(),
                args.strip_suffix(')')
                    .ok_or_else(|| invalid("invalid partition expression"))?
                    .trim(),
            )
        } else {
            (String::new(), expr)
        };
        if func == "RANGE_BUCKET" {
            let (field, range) = args
                .split_once(',')
                .ok_or_else(|| invalid("invalid range partition"))?;
            let field = identifier(field)?;
            let range = range.trim();
            let (name, args) = range
                .split_once('(')
                .ok_or_else(|| invalid("invalid range partition"))?;
            if !name.trim().eq_ignore_ascii_case("GENERATE_ARRAY") {
                return Err(invalid("invalid range partition"));
            }
            let numbers = args
                .strip_suffix(')')
                .ok_or_else(|| invalid("invalid range partition"))?
                .split(',')
                .map(|s| {
                    s.trim()
                        .parse::<i64>()
                        .map_err(|_| invalid("invalid range partition"))
                })
                .collect::<Result<Vec<_>>>()?;
            if !(2..=3).contains(&numbers.len()) {
                return Err(invalid("invalid range partition"));
            }
            let step = numbers.get(2).copied().unwrap_or(1);
            if numbers[0] >= numbers[1] || step <= 0 {
                return Err(invalid("invalid range partition"));
            }
            resource["rangePartitioning"] = json!({"field":field,"range":{"start":numbers[0].to_string(),"end":numbers[1].to_string(),"interval":step.to_string()}});
            partition_type = Some((field, "BIGINT"));
            let (start, end) = (numbers[0], numbers[1]);
            let column = googlesql::ident(field);
            keys.push(format!("CASE WHEN {column} >= {start} AND {column} < {end} THEN (CAST({column} AS HUGEINT) - ({start})) // {step} END"));
        } else {
            let (field, granularity, expected) = if expr.eq_ignore_ascii_case("_PARTITIONDATE") {
                (None, "DAY", "DATE")
            } else if func.is_empty() {
                (Some(identifier(expr)?), "DAY", "DATE")
            } else if func == "DATE" {
                (
                    if args.eq_ignore_ascii_case("_PARTITIONTIME") {
                        None
                    } else {
                        Some(identifier(args)?)
                    },
                    "DAY",
                    "TEMPORAL",
                )
            } else if matches!(
                func.as_str(),
                "DATE_TRUNC" | "TIMESTAMP_TRUNC" | "DATETIME_TRUNC"
            ) {
                let (field, granularity) = args
                    .split_once(',')
                    .ok_or_else(|| invalid("invalid partition expression"))?;
                let granularity = granularity.trim();
                if !["HOUR", "DAY", "MONTH", "YEAR"]
                    .iter()
                    .any(|v| granularity.eq_ignore_ascii_case(v))
                    || func == "DATE_TRUNC" && granularity.eq_ignore_ascii_case("HOUR")
                {
                    return Err(invalid("invalid partition granularity"));
                }
                (
                    if field.trim().eq_ignore_ascii_case("_PARTITIONTIME") {
                        None
                    } else {
                        Some(identifier(field)?)
                    },
                    granularity,
                    if func == "DATE_TRUNC" {
                        "DATE"
                    } else if func == "TIMESTAMP_TRUNC" {
                        "TIMESTAMP WITH TIME ZONE"
                    } else {
                        "TIMESTAMP"
                    },
                )
            } else {
                return Err(invalid("invalid partition expression"));
            };
            resource["timePartitioning"] = json!({"type":granularity.to_ascii_uppercase()});
            if let Some(field) = field {
                resource["timePartitioning"]["field"] = json!(field);
                partition_type = Some((field, expected));
                let column = googlesql::ident(field);
                keys.push(format!(
                    "date_trunc('{granularity}', CAST({column} AS TIMESTAMP))"
                ));
            }
        }
    }
    Ok(partition_type)
}

fn materialized_options(
    sql: &str,
    tokens: &[crate::lex::Token],
    start: usize,
) -> Result<(Value, usize)> {
    let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| t.keyword(word));
    if !is(start, "OPTIONS") || !is(start + 1, "(") {
        return Err(invalid("expected materialized view options"));
    }
    let close = crate::lex::closing_parenthesis(tokens, start + 1)
        .ok_or_else(|| invalid("invalid materialized view options"))?;
    let mut result = json!({});
    let mut i = start + 2;
    while i < close {
        let key = tokens[i].text.to_ascii_lowercase();
        i += 1;
        if !is(i, "=") {
            return Err(invalid("invalid materialized view options"));
        }
        i += 1;
        let begin = i;
        while i < close && !is(i, ",") {
            i += 1;
        }
        if begin == i {
            return Err(invalid("invalid materialized view options"));
        }
        let value = sql[tokens[begin].start..tokens[i - 1].end].trim();
        match key.as_str() {
            "enable_refresh" if result["enableRefresh"].is_null() => {
                let enabled = if value.eq_ignore_ascii_case("TRUE") {
                    true
                } else if value.eq_ignore_ascii_case("FALSE") {
                    false
                } else {
                    return Err(invalid("invalid refresh setting"));
                };
                result["enableRefresh"] = json!(enabled);
            }
            "refresh_interval_minutes" if result["refreshIntervalMs"].is_null() => {
                let minutes = value
                    .parse::<f64>()
                    .map_err(|_| invalid("invalid refresh interval"))?;
                if !minutes.is_finite() || !(1.0..=10080.0).contains(&minutes) {
                    return Err(invalid("invalid refresh interval"));
                }
                result["refreshIntervalMs"] =
                    json!(((minutes * 60_000.0).round() as u64).to_string());
            }
            _ => return Err(invalid("invalid materialized view option")),
        }
        if i < close {
            i += 1;
            if i == close {
                return Err(invalid("invalid materialized view options"));
            }
        }
    }
    Ok((result, close + 1))
}

pub(super) fn execute(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    sql: &str,
    config: &Value,
    tokens: &[crate::lex::Token],
    script_query: Option<(&Connection, String, Vec<duckdb::types::Value>)>,
) -> Result<bool> {
    if super::external_ddl::execute(engine, project, default, sql, tokens)? {
        return Ok(true);
    }
    if tokens.iter().take(4).any(|t| t.keyword("PROPERTY"))
        && graph::execute(engine, project, default, sql)?
    {
        return Ok(true);
    }
    let first = googlesql::first_keyword(sql);
    let is_create = first.eq_ignore_ascii_case("CREATE");
    let is_drop = first.eq_ignore_ascii_case("DROP");
    if first.eq_ignore_ascii_case("ALTER") {
        if tokens.get(1).is_some_and(|t| t.keyword("MATERIALIZED"))
            && tokens.get(2).is_some_and(|t| t.keyword("VIEW"))
        {
            let ((p, d, t), end) = crate::lex::table_reference(tokens, 3, project, default)
                .ok_or_else(|| invalid("invalid materialized view name"))?;
            if !tokens.get(end).is_some_and(|t| t.keyword("SET")) {
                return Err(invalid("expected SET OPTIONS"));
            }
            let (options, next) = materialized_options(sql, tokens, end + 1)?;
            if next < tokens.len() && !(next + 1 == tokens.len() && tokens[next].keyword(";")) {
                return Err(invalid("invalid materialized view options"));
            }
            let table = engine.get_table(p, d, t)?;
            if table["type"] != "MATERIALIZED_VIEW" {
                return Err(invalid("not a materialized view"));
            }
            engine.update_table(p, d, t, json!({"materializedView":options}), false)?;
            return Ok(true);
        }
        return handle_alter(engine, project, default, sql);
    }
    if !is_create && !is_drop {
        return Ok(false);
    }
    let keyword = |i: usize, word: &str| tokens.get(i).is_some_and(|t| t.keyword(word));
    let mut index = 1;
    let replace = is_create && keyword(index, "OR") && keyword(index + 1, "REPLACE");
    if replace {
        index += 2;
    }
    if keyword(index, "MATERIALIZED") && keyword(index + 1, "VIEW") {
        index += 2;
        let conditional = if keyword(index, "IF") {
            if is_create && keyword(index + 1, "NOT") && keyword(index + 2, "EXISTS") {
                index += 3;
                true
            } else if is_drop && keyword(index + 1, "EXISTS") {
                index += 2;
                true
            } else {
                return Err(invalid("invalid materialized view statement"));
            }
        } else {
            false
        };
        if replace {
            return Err(invalid("materialized view replacement is unsupported"));
        }
        let ((p, d, t), end) = crate::lex::table_reference(tokens, index, project, default)
            .ok_or_else(|| invalid("invalid materialized view name"))?;
        if is_drop {
            if tokens[end..].iter().any(|token| token.text != ";") {
                return Err(invalid("invalid DROP MATERIALIZED VIEW statement"));
            }
            match engine.get_table(p, d, t) {
                Ok(table) if table["type"] == "MATERIALIZED_VIEW" => {
                    engine.delete_table(p, d, t)?
                }
                Err(Error::NotFound(_)) if conditional => {}
                Err(error) => return Err(error),
                _ => return Err(invalid("not a materialized view")),
            }
        } else {
            let (options, as_index) = if keyword(end, "OPTIONS") {
                materialized_options(sql, tokens, end)?
            } else {
                (json!({}), end)
            };
            if !keyword(as_index, "AS") {
                return Err(invalid("expected AS in CREATE MATERIALIZED VIEW"));
            }
            if conditional {
                match engine.get_table(p, d, t) {
                    Ok(_) => return Ok(true),
                    Err(Error::NotFound(_)) => {}
                    Err(error) => return Err(error),
                }
            }
            let query = sql[tokens[as_index].end..]
                .trim()
                .trim_end_matches(';')
                .trim();
            let mut definition = options;
            definition["query"] = json!(query);
            engine.create_table(
                p,
                d,
                json!({"tableReference":{"tableId":t},"materializedView":definition}),
            )?;
        }
        return Ok(true);
    }
    if let Some(target) = crate::lex::ddl_table_target(tokens, project, default) {
        let (p, d, t) = target.table;
        let end = target.end;
        let conditional = target.conditional;
        let replace = target.replace;
        let empty = match engine.is_empty_table(p, d, t) {
            Ok(value) => value,
            Err(Error::NotFound(_)) => false,
            Err(error) => return Err(error),
        };
        if empty {
            if is_drop {
                if engine
                    .get_table(p, d, t)?
                    .get("type")
                    .is_some_and(|kind| kind == "EXTERNAL")
                {
                    return Err(Error::InvalidQuery(
                        "table is external; use DROP EXTERNAL TABLE".into(),
                    ));
                }
                let tail = &tokens[end..];
                if !tail.is_empty() && !(tail.len() == 1 && !tail[0].quoted && tail[0].text == ";")
                {
                    return Err(Error::InvalidQuery("Invalid DROP TABLE statement".into()));
                }
                engine.delete_table(p, d, t)?;
                return Ok(true);
            }
            if conditional && !replace {
                if tokens
                    .iter()
                    .enumerate()
                    .any(|(i, token)| !token.quoted && token.text == ";" && i + 1 != tokens.len())
                {
                    return Err(Error::InvalidQuery("Expected a single statement".into()));
                }
                return Ok(true);
            }
            return Err(Error::Conflict(format!(
                "Already Exists: Table {p}:{d}.{t}"
            )));
        }
    }
    if keyword(1, "SCHEMA") {
        use bigquerysql::ast::{DropMode, SchemaObjectKind, StatementKind};
        let statement = frontend::on_parser_stack(|| bigquerysql::parse(sql))
            .map_err(|_| Error::InvalidQuery("Invalid SCHEMA statement".into()))?;
        let (name, conditional, cascade) = match &statement.kind {
            StatementKind::CreateSchema(schema)
                if !schema.is_or_replace
                    && schema.collate.is_none()
                    && schema.options.is_none() =>
            {
                (&schema.name, schema.is_if_not_exists, false)
            }
            StatementKind::Drop(drop) if drop.object_kind == SchemaObjectKind::Schema => (
                &drop.name,
                drop.is_if_exists,
                drop.drop_mode == DropMode::Cascade,
            ),
            _ => return Err(Error::InvalidQuery("Invalid SCHEMA statement".into())),
        };
        let parts: Vec<_> = name
            .names
            .iter()
            .flat_map(|name| name.name.split('.'))
            .collect();
        let (project, dataset) = match parts.as_slice() {
            [dataset] => (project, *dataset),
            [project, dataset] if !project.is_empty() => (*project, *dataset),
            _ => return Err(Error::InvalidQuery("Invalid dataset name".into())),
        };
        let result = if is_create {
            engine
                .create_dataset(project, json!({"datasetReference":{"datasetId":dataset}}))
                .map(|_| ())
        } else {
            engine.delete_dataset(project, dataset, cascade)
        };
        match result {
            Ok(()) => {}
            Err(Error::Conflict(_)) if is_create && conditional => {}
            Err(Error::NotFound(_)) if is_drop && conditional => {}
            Err(Error::Invalid(message)) => return Err(Error::InvalidQuery(message)),
            Err(error) => return Err(error),
        }
        return Ok(true);
    }
    if !is_create {
        return Ok(false);
    }
    let Some(target) = lex::ddl_table_target(tokens, project, default) else {
        return Ok(false);
    };
    let depths = lex::depths(tokens);
    let as_index = tokens
        .iter()
        .enumerate()
        .skip(target.end)
        .find(|(i, token)| depths[*i] == 0 && token.keyword("AS"))
        .map(|(i, _)| i);
    let header = as_index.map(|i| format!("{} SELECT 1", &sql[..tokens[i].end]));
    let statement =
        match frontend::on_parser_stack(|| bigquerysql::parse(header.as_deref().unwrap_or(sql))) {
            Ok(statement) => statement,
            Err(_) => {
                if tokens
                    .iter()
                    .enumerate()
                    .take(as_index.unwrap_or(tokens.len()))
                    .any(|(i, token)| {
                        depths[i] == 0 && (token.keyword("PARTITION") || token.keyword("CLUSTER"))
                    })
                {
                    return Err(invalid("invalid partition or cluster clause"));
                }
                return Ok(false);
            }
        };
    let bigquerysql::ast::StatementKind::CreateTable(table) = statement.kind else {
        return Ok(false);
    };
    let typed_ctas = table.elements.is_some() && table.query.is_some();
    let special_type = table.query.is_none()
        && tokens.iter().enumerate().any(|(i, token)| {
            token.keyword("GEOGRAPHY")
                || token.keyword("VECTOR")
                || (token.keyword("RANGE") && tokens.get(i + 1).is_some_and(|t| t.keyword("<")))
                || ([
                    "STRING",
                    "BYTES",
                    "NUMERIC",
                    "DECIMAL",
                    "BIGNUMERIC",
                    "BIGDECIMAL",
                ]
                .iter()
                .any(|name| token.keyword(name))
                    && tokens.get(i + 1).is_some_and(|t| t.keyword("(")))
        });
    if table.partition_by.is_none()
        && table.cluster_by.is_none()
        && !typed_ctas
        && !special_type
        && table.options.is_none()
    {
        return Ok(false);
    }
    let (p, d, t) = target.table;
    let replace = target.replace;
    let if_not_exists = target.conditional;
    let name_end = tokens[target.end - 1].end;
    let normalized = |span: bigquerysql::Span| {
        tokens
            .iter()
            .filter(|t| t.start >= span.start && t.end <= span.end)
            .map(|t| &sql[t.start..t.end])
            .collect::<String>()
    };
    let partition = table
        .partition_by
        .as_ref()
        .map(|partition| {
            if partition.hint.is_some() || partition.exprs.len() != 1 {
                return Err(invalid("invalid partition expression"));
            }
            Ok(normalized(partition.exprs[0].span()))
        })
        .transpose()?;
    let clustering = table.cluster_by.as_ref().map(|cluster| {
        cluster
            .exprs
            .iter()
            .map(|expr| normalized(expr.span()))
            .collect::<Vec<_>>()
            .join(",")
    });
    let query_start = as_index
        .map(|i| {
            tokens
                .get(i + 1)
                .map(|t| t.start)
                .ok_or_else(|| invalid("missing CTAS query"))
        })
        .transpose()?;
    let as_start = as_index.map(|i| tokens[i].start);
    let ddl_end = [
        table.partition_by.as_ref().map(|p| p.span.start),
        table.cluster_by.as_ref().map(|c| c.span.start),
        table.options.as_ref().and_then(|o| {
            tokens
                .iter()
                .rev()
                .find(|t| t.end <= o.span.start && t.keyword("OPTIONS"))
                .map(|t| t.start)
        }),
        as_start,
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or(sql.len());
    let fields = clustering
        .as_deref()
        .map(|s| s.split(',').map(identifier).collect::<Result<Vec<_>>>())
        .transpose()?
        .unwrap_or_default();
    if fields.len() > 4
        || fields
            .iter()
            .enumerate()
            .any(|(i, f)| fields[..i].iter().any(|x| x.eq_ignore_ascii_case(f)))
    {
        return Err(invalid("invalid clustering columns"));
    }
    let dataset = engine.get_dataset(p, d)?;
    let now = catalog::now_ms();
    let mut resource = json!({
        "kind":"bigquery#table", "id":format!("{p}:{d}.{t}"),
        "selfLink":format!("https://www.googleapis.com/bigquery/v2/projects/{p}/datasets/{d}/tables/{t}"),
        "type":"TABLE", "tableReference":{"projectId":p,"datasetId":d,"tableId":t},
        "location":dataset["location"], "creationTime":now, "lastModifiedTime":now
    });
    if let Some(options) = &table.options {
        let patch = table_options(options)?;
        resource["description"] = patch["description"].clone();
    }
    let mut keys = Vec::new();
    let partition_type = partition_metadata(&mut resource, partition.as_deref(), &mut keys)?;
    if query_start.is_some() && partition.is_some() && partition_type.is_none() {
        return Err(invalid("ingestion-time partitioning does not support CTAS"));
    }
    if !fields.is_empty() {
        resource["clustering"] = json!({"fields":fields});
    }
    let mut ddl_sql = sql[..ddl_end].to_owned();
    let mut geo_fields = Vec::new();
    let mut replacements = Vec::new();
    let mut range_types = Vec::new();
    let mut constraints = Vec::new();
    let mut depth = 0usize;
    let mut vector_type_end = 0;
    for (index, token) in tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| token.start >= name_end && token.end <= ddl_sql.len())
    {
        if token.start < vector_type_end {
            continue;
        }
        if token.text == "(" && !token.quoted {
            depth += 1;
            continue;
        }
        if token.text == ")" && !token.quoted {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth == 1
            && !token.quoted
            && (token.text.eq_ignore_ascii_case("ARRAY")
                || token.text.eq_ignore_ascii_case("STRUCT"))
            && tokens.get(index + 1).is_some_and(|t| t.text == "<")
        {
            let mut nesting = 0usize;
            let mut end = None;
            for item in &tokens[index + 1..] {
                if item.start >= ddl_sql.len() {
                    break;
                }
                if item.quoted {
                    continue;
                }
                if item.text == "<" {
                    nesting += 1;
                }
                if item.text == ">" && nesting > 0 {
                    nesting -= 1;
                    if nesting == 0 {
                        end = Some(item.end);
                        break;
                    }
                }
            }
            let end = end.ok_or_else(|| invalid("invalid nested type"))?;
            let typ = &sql[token.start..end];
            if typ.to_ascii_uppercase().contains("VECTOR") {
                let physical = googlesql::translate_structured_type(typ).map_err(invalid)?;
                let mut marker = format!("__bq_declared_vector_{}", range_types.len());
                while sql.to_ascii_lowercase().contains(&marker) {
                    marker.push('_');
                }
                range_types.push((marker.clone(), physical));
                replacements.push((token.start, end, marker));
                vector_type_end = end;
                continue;
            }
        }
        if depth == 1
            && token.keyword("VECTOR")
            && index >= 2
            && matches!(tokens[index - 2].text.as_str(), "(" | ",")
        {
            let end = if tokens.get(index + 1).is_some_and(|t| t.text == "(") {
                if !tokens.get(index + 3).is_some_and(|t| t.text == ")") {
                    return Err(invalid("invalid VECTOR type"));
                }
                tokens[index + 3].end
            } else {
                token.end
            };
            let physical =
                googlesql::translate_structured_type(&sql[token.start..end]).map_err(invalid)?;
            let mut marker = format!("__bq_declared_vector_{}", range_types.len());
            while sql.to_ascii_lowercase().contains(&marker) {
                marker.push('_');
            }
            range_types.push((marker.clone(), physical));
            replacements.push((token.start, end, marker));
        }
        if !token.quoted
            && ["NUMERIC", "DECIMAL", "BIGNUMERIC", "BIGDECIMAL"]
                .iter()
                .any(|name| token.text.eq_ignore_ascii_case(name))
            && tokens.get(index + 1).is_some_and(|t| t.text == "(")
            && (depth > 1
                || tokens
                    .get(index.wrapping_sub(1))
                    .is_some_and(|t| t.text == "<")
                || tokens
                    .get(index.wrapping_sub(2))
                    .is_some_and(|t| t.text == "<"))
        {
            return Err(invalid(
                if token.keyword("BIGNUMERIC") || token.keyword("BIGDECIMAL") {
                    "parameterized BIGNUMERIC is unsupported"
                } else {
                    "parameterized nested decimal DDL is unsupported"
                },
            ));
        }
        if !token.quoted
            && (token.text.eq_ignore_ascii_case("STRING")
                || token.text.eq_ignore_ascii_case("BYTES"))
            && tokens.get(index + 1).is_some_and(|t| t.text == "(")
            && (depth > 1
                || tokens
                    .get(index.wrapping_sub(1))
                    .is_some_and(|t| t.text == "<"))
        {
            return Err(invalid(
                "maximum length on nested or repeated fields is unsupported",
            ));
        }
        if depth == 1
            && token.keyword("RANGE")
            && index >= 2
            && matches!(tokens[index - 2].text.as_str(), "(" | ",")
            && tokens.get(index + 1).is_some_and(|t| t.text == "<")
        {
            let element = tokens
                .get(index + 2)
                .filter(|t| !t.quoted)
                .ok_or_else(|| invalid("invalid range element type"))?
                .text
                .to_ascii_uppercase();
            if !["DATE", "DATETIME", "TIMESTAMP"].contains(&element.as_str())
                || !tokens.get(index + 3).is_some_and(|t| t.text == ">")
            {
                return Err(invalid("invalid range element type"));
            }
            let field = json!({"name": tokens[index - 1].text, "type": "RANGE", "rangeElementType": {"type": element}});
            let mut marker = format!("__bq_declared_range_{}", range_types.len());
            while sql.to_ascii_lowercase().contains(&marker) {
                marker.push('_');
            }
            range_types.push((marker.clone(), crate::types::sql_type(&field)?));
            replacements.push((token.start, tokens[index + 3].end, marker));
        }
        if depth == 1
            && token.keyword("GEOGRAPHY")
            && index >= 2
            && matches!(tokens[index - 2].text.as_str(), "(" | ",")
        {
            geo_fields.push(
                json!({"name": tokens[index - 1].text, "type": "GEOGRAPHY", "mode": "NULLABLE"}),
            );
            replacements.push((
                token.start,
                token.end,
                if cfg!(feature = "geo") {
                    "GEOMETRY"
                } else {
                    "STRING"
                }
                .to_owned(),
            ));
        }
        if depth == 1
            && token.keyword("BYTES")
            && index >= 2
            && matches!(tokens[index - 2].text.as_str(), "(" | ",")
            && !tokens.get(index + 1).is_some_and(|t| t.text == "(")
        {
            replacements.push((token.start, token.end, "BLOB".into()));
        }
        if depth == 1
            && !token.quoted
            && ["NUMERIC", "DECIMAL", "BIGNUMERIC", "BIGDECIMAL"]
                .iter()
                .any(|name| token.text.eq_ignore_ascii_case(name))
            && index >= 2
            && matches!(tokens[index - 2].text.as_str(), "(" | ",")
            && tokens.get(index + 1).is_some_and(|t| t.text == "(")
        {
            let precision = tokens
                .get(index + 2)
                .and_then(|t| t.text.parse::<u64>().ok())
                .ok_or_else(|| invalid("invalid decimal precision"))?;
            let (end, scale) = if tokens.get(index + 3).is_some_and(|t| t.text == ",") {
                let scale = tokens
                    .get(index + 4)
                    .and_then(|t| t.text.parse::<u64>().ok())
                    .ok_or_else(|| invalid("invalid decimal scale"))?;
                (index + 5, Some(scale))
            } else {
                (index + 3, None)
            };
            if !tokens.get(end).is_some_and(|t| t.text == ")") {
                return Err(invalid("invalid decimal type"));
            }
            let required = tokens
                .get(end + 1)
                .is_some_and(|t| t.text.eq_ignore_ascii_case("NOT"))
                && tokens
                    .get(end + 2)
                    .is_some_and(|t| t.text.eq_ignore_ascii_case("NULL"));
            let big = token.text.eq_ignore_ascii_case("BIGNUMERIC")
                || token.text.eq_ignore_ascii_case("BIGDECIMAL");
            let mut field = json!({"name":tokens[index - 1].text,"type":if big {"BIGNUMERIC"} else {"NUMERIC"},"mode":if required {"REQUIRED"} else {"NULLABLE"},"precision":precision.to_string()});
            if let Some(scale) = scale {
                field["scale"] = json!(scale.to_string());
            }
            if let Some(check) = catalog::bignumeric_constraint(&field)? {
                constraints.push(check);
            }
            replacements.push((
                token.start,
                tokens[end].end,
                if big {
                    "BIGNUMERIC".into()
                } else {
                    crate::types::sql_type(&field)?
                },
            ));
            geo_fields.push(field);
        }
        if depth == 1
            && !token.quoted
            && (token.text.eq_ignore_ascii_case("STRING")
                || token.text.eq_ignore_ascii_case("BYTES"))
            && index >= 2
            && matches!(tokens[index - 2].text.as_str(), "(" | ",")
            && tokens.get(index + 1).is_some_and(|t| t.text == "(")
        {
            let length = tokens
                .get(index + 2)
                .and_then(|t| t.text.parse::<u64>().ok())
                .ok_or_else(|| invalid("invalid maximum length"))?;
            if !tokens.get(index + 3).is_some_and(|t| t.text == ")") {
                return Err(invalid("invalid maximum length"));
            }
            let required = tokens
                .get(index + 4)
                .is_some_and(|t| t.text.eq_ignore_ascii_case("NOT"))
                && tokens
                    .get(index + 5)
                    .is_some_and(|t| t.text.eq_ignore_ascii_case("NULL"));
            let field = json!({"name":tokens[index - 1].text,"type":token.text.to_ascii_uppercase(),"mode":if required {"REQUIRED"} else {"NULLABLE"},"maxLength":length.to_string()});
            constraints.push(
                catalog::length_constraint(&field)?
                    .ok_or_else(|| invalid("invalid maximum length"))?,
            );
            replacements.push((
                token.start,
                tokens[index + 3].end,
                crate::types::sql_type(&field)?,
            ));
            geo_fields.push(field);
        }
    }
    for (start, end, replacement) in replacements.into_iter().rev() {
        ddl_sql.replace_range(start..end, &replacement);
    }
    if !geo_fields.is_empty() {
        resource["schema"]["fields"] = json!(geo_fields);
    }
    let (mut native, mut values) = if query_start.is_some() && !typed_ctas {
        (
            format!(
                "CREATE {}TABLE {}{}",
                if replace { "OR REPLACE " } else { "" },
                if if_not_exists { "IF NOT EXISTS " } else { "" },
                tbl(p, d, t),
            ),
            Vec::new(),
        )
    } else {
        bind_sql(project, default, &ddl_sql, config)?
    };
    for (marker, typ) in range_types {
        native = native.replace(&marker, &typ);
    }
    if !constraints.is_empty() {
        let close = native
            .rfind(')')
            .ok_or_else(|| invalid("invalid table definition"))?;
        native.insert_str(close, &format!(", {}", constraints.join(", ")));
    }
    let mut insert = None;
    let mut deferred_query = None;
    if let Some(start) = query_start {
        let end = tokens
            .last()
            .filter(|t| !t.quoted && t.text == ";")
            .map_or(sql.len(), |t| t.start);
        let (query, params) = if let Some((_, query, params)) = &script_query {
            (query.clone(), params.clone())
        } else {
            let prepared = (frontend::Binder {
                engine,
                db: None,
                project,
                dataset: default,
                config,
            })
            .prepare(&sql[start..end], true)?;
            (prepared.sql, prepared.values)
        };
        // Sort after LIMIT so row-group pruning doesn't change which rows are materialized.
        keys.extend(fields.iter().map(|name| googlesql::ident(name)));
        let order = keys.join(", ");
        if typed_ctas {
            insert = Some((query, params, order));
        } else {
            deferred_query = Some((query, params, order));
        }
    }
    let owned_db = if script_query.is_none() {
        Some(engine.lock()?)
    } else {
        None
    };
    let db = script_query
        .as_ref()
        .map(|(db, _, _)| *db)
        .or_else(|| owned_db.as_deref().map(|db| &**db))
        .unwrap();
    if let Some((query, params, order)) = deferred_query {
        let query =
            crate::union_struct::rewrite(db, &query, &params, engine.cancellation.as_deref())?
                .unwrap_or(query);
        native.push_str(&format!("\nAS SELECT * FROM ({query}\n)"));
        if !order.is_empty() {
            native.push_str(&format!(" ORDER BY {order}"));
        }
        values.extend(params);
    }
    if let Some((query, params, _)) = &mut insert
        && let Some(rewritten) =
            crate::union_struct::rewrite(db, query, params, engine.cancellation.as_deref())?
    {
        *query = rewritten;
    }
    let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_schema=? AND table_name=?)", duckdb::params![ns(p,d),t], |r| r.get(0))?;
    if exists && if_not_exists {
        return Ok(true);
    }
    if exists && !replace {
        return Err(Error::Conflict(format!(
            "Already Exists: Table {p}:{d}.{t}"
        )));
    }
    let native = crate::wildcard::expand(db, native)?;
    let query_error = |error| {
        crate::diagnostics::query(
            error,
            Some(sql),
            project,
            default,
            config["location"].as_str().unwrap_or("US"),
        )
    };
    transaction(db, || {
        let staged = if exists
            && replace
            && let Some((query, params, _)) = &insert
        {
            let name: String =
                db.query_row("SELECT '__bq_ctas_stage_' || uuid()::VARCHAR", [], |row| {
                    row.get(0)
                })?;
            let query = crate::wildcard::expand(db, query.clone())?;
            db.execute(
                &format!("CREATE TEMP TABLE {} AS {query}", googlesql::ident(&name)),
                duckdb::params_from_iter(params.iter()),
            )
            .map_err(&query_error)?;
            Some(name)
        } else {
            None
        };
        db.execute(&native, duckdb::params_from_iter(values.iter()))
            .map_err(&query_error)?;
        if let Some((query, params, order)) = &insert {
            let query = if let Some(name) = &staged {
                format!("SELECT * FROM temp.main.{}", googlesql::ident(name))
            } else {
                crate::wildcard::expand(db, query.clone())?
            };
            let params = if staged.is_some() {
                &[][..]
            } else {
                params.as_slice()
            };
            let schema = {
                let mut statement =
                    db.prepare(&format!("SELECT * FROM {} LIMIT 0", tbl(p, d, t)))?;
                let stream = statement.stream_arrow([])?;
                schema_from_arrow(&stream.get_schema())
            };
            let fields = schema["fields"]
                .as_array()
                .ok_or_else(|| invalid("invalid table schema"))?;
            let query = coerce_insert_source(db, &query, params, fields)?.unwrap_or(query);
            let query = if order.is_empty() {
                query
            } else {
                let names = fields
                    .iter()
                    .map(|field| {
                        field["name"]
                            .as_str()
                            .map(googlesql::ident)
                            .ok_or_else(|| invalid("invalid table schema"))
                    })
                    .collect::<Result<Vec<_>>>()?
                    .join(", ");
                format!("SELECT * FROM ({query}\n) AS __bq_ctas({names}) ORDER BY {order}")
            };
            let query = format!("INSERT INTO {} {query}", tbl(p, d, t));
            db.execute(&query, duckdb::params_from_iter(params.iter()))
                .map_err(&query_error)?;
        }
        if let Some(name) = &staged {
            db.execute(
                &format!("DROP TABLE temp.main.{}", googlesql::ident(name)),
                [],
            )?;
        }
        let mut stmt = db.prepare("SELECT column_name, data_type FROM information_schema.columns WHERE table_schema=? AND table_name=?")?;
        let columns = stmt
            .query_map(duckdb::params![ns(p, d), t], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let find = |name: &str| {
            columns
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .ok_or_else(|| invalid("partition or clustering column not found"))
        };
        if let Some((field, expected)) = partition_type {
            let typ = &find(field)?.1;
            if !typ.eq_ignore_ascii_case(expected)
                && !(expected == "BIGINT" && integer_type(typ))
                && !(expected == "TEMPORAL"
                    && (typ.eq_ignore_ascii_case("TIMESTAMP")
                        || typ.eq_ignore_ascii_case("TIMESTAMP WITH TIME ZONE")))
            {
                return Err(invalid("invalid partition field type"));
            }
        }
        for field in &fields {
            let typ = &find(field)?.1;
            if !integer_type(typ)
                && !typ.to_ascii_uppercase().starts_with("DECIMAL(")
                && ![
                    "VARCHAR",
                    "BOOLEAN",
                    "DATE",
                    "TIMESTAMP",
                    "TIMESTAMP WITH TIME ZONE",
                    "GEOMETRY",
                ]
                .iter()
                .any(|t| typ.eq_ignore_ascii_case(t))
            {
                return Err(invalid("invalid clustering field type"));
            }
        }
        catalog::set_resource(db, p, d, t, false, &resource)
    })?;
    Ok(true)
}

fn handle_alter(engine: &Engine, project: &str, default: Option<&str>, sql: &str) -> Result<bool> {
    use bigquerysql::ast::{AlterAction, AlterKind, StatementKind};

    let Ok(statement) = frontend::on_parser_stack(|| bigquerysql::parse(sql)) else {
        return Ok(false);
    };
    let StatementKind::Alter(alter) = &statement.kind else {
        return Ok(false);
    };
    if alter.kind != AlterKind::Table {
        return Ok(false);
    }
    let columns: Vec<_> = alter
        .actions
        .actions
        .iter()
        .filter_map(|action| match action {
            AlterAction::DropColumn { name, .. } | AlterAction::RenameColumn { name, .. } => {
                Some(name.as_str())
            }
            _ => None,
        })
        .collect();
    let parts: Vec<_> = alter
        .name
        .names
        .iter()
        .flat_map(|name| name.name.split('.'))
        .collect();
    let (project, dataset, table) = match parts.as_slice() {
        [p, d, t] => (*p, *d, *t),
        [d, t] => (project, *d, *t),
        [t] if default.is_some() => (project, default.unwrap(), *t),
        _ => return Ok(false),
    };
    if let [AlterAction::SetOptions { options, .. }] = alter.actions.actions.as_slice() {
        let patch = table_options(options)?;
        return match engine.update_table(project, dataset, table, patch, false) {
            Err(Error::NotFound(_)) if alter.is_if_exists => Ok(true),
            Err(error) => Err(error),
            Ok(_) => Ok(true),
        };
    }
    if columns.is_empty() {
        return Ok(false);
    }
    let resource = match engine.get_table(project, dataset, table) {
        Ok(resource) => resource,
        Err(Error::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    for name in columns {
        let partitioned = ["timePartitioning", "rangePartitioning"].iter().any(|key| {
            resource[key]["field"]
                .as_str()
                .is_some_and(|field| field.eq_ignore_ascii_case(name))
        });
        let clustered = resource["clustering"]["fields"]
            .as_array()
            .is_some_and(|fields| {
                fields.iter().any(|field| {
                    field
                        .as_str()
                        .is_some_and(|field| field.eq_ignore_ascii_case(name))
                })
            });
        if partitioned || clustered {
            return Err(Error::InvalidQuery(
                "Cannot rename or drop a partitioning or clustering column".into(),
            ));
        }
    }
    Ok(false)
}
