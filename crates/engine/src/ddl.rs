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

pub(super) fn execute(
    engine: &Engine,
    project: &str,
    default: Option<&str>,
    sql: &str,
    config: &Value,
    tokens: &[crate::lex::Token],
) -> Result<bool> {
    if tokens
        .iter()
        .take(4)
        .any(|t| !t.quoted && t.text.eq_ignore_ascii_case("PROPERTY"))
        && graph::execute(engine, project, default, sql)?
    {
        return Ok(true);
    }
    let first = googlesql::first_keyword(sql);
    let is_create = first.eq_ignore_ascii_case("CREATE");
    let is_drop = first.eq_ignore_ascii_case("DROP");
    if !is_create && !is_drop {
        return Ok(false);
    }
    let keyword = |i: usize, word: &str| {
        tokens
            .get(i)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
    };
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
        let mut index = 2;
        let conditional = if is_create {
            keyword(index, "IF") && keyword(index + 1, "NOT") && keyword(index + 2, "EXISTS")
        } else {
            keyword(index, "IF") && keyword(index + 1, "EXISTS")
        };
        if conditional {
            index += if is_create { 3 } else { 2 };
        }
        let token = tokens
            .get(index)
            .ok_or_else(|| Error::InvalidQuery("Missing dataset name".into()))?;
        let mut parts = Vec::new();
        let mut token = token;
        loop {
            if token.quoted && sql.as_bytes()[token.start] != b'`' {
                return Err(Error::InvalidQuery("Invalid dataset name".into()));
            }
            parts.push(token.text.as_str());
            index += 1;
            if !tokens
                .get(index)
                .is_some_and(|token| !token.quoted && token.text == ".")
            {
                break;
            }
            token = tokens
                .get(index + 1)
                .ok_or_else(|| Error::InvalidQuery("Invalid dataset name".into()))?;
            index += 1;
        }
        let cascade = if is_drop && keyword(index, "CASCADE") {
            index += 1;
            true
        } else {
            if is_drop && keyword(index, "RESTRICT") {
                index += 1;
            }
            false
        };
        if tokens
            .get(index)
            .is_some_and(|t| !t.quoted && t.text == ";")
        {
            index += 1;
        }
        if index != tokens.len() {
            return Err(Error::InvalidQuery("Invalid SCHEMA statement".into()));
        }
        let full = parts.join(".");
        let parts: Vec<_> = full.split('.').collect();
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
    let mut words = Vec::new();
    let mut depth = 0usize;
    for (i, token) in tokens.iter().enumerate() {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            _ if depth == 0 => {
                let kind = if keyword(i, "PARTITION") && keyword(i + 1, "BY") {
                    Some(("PARTITION BY", tokens[i + 1].end))
                } else if keyword(i, "CLUSTER") && keyword(i + 1, "BY") {
                    Some(("CLUSTER BY", tokens[i + 1].end))
                } else if keyword(i, "AS") {
                    Some(("AS", token.end))
                } else {
                    None
                };
                if let Some((kind, end)) = kind {
                    words.push((token.start, end, kind));
                }
            }
            _ => {}
        }
    }
    let is_table =
        keyword(1, "TABLE") || keyword(1, "OR") && keyword(2, "REPLACE") && keyword(3, "TABLE");
    let typed_ctas = is_table
        .then(|| {
            words
                .iter()
                .position(|(_, _, kind)| *kind == "AS")
                .filter(|&index| {
                    let before = sql[..words[index].0].trim_end();
                    before.ends_with(')')
                        && tokens
                            .iter()
                            .take_while(|token| token.start < words[index].0)
                            .any(|token| !token.quoted && token.text == "(")
                })
        })
        .flatten();
    let first = match words
        .iter()
        .position(|(_, _, kind)| *kind == "PARTITION BY" || *kind == "CLUSTER BY")
    {
        Some(index) => index,
        None if typed_ctas.is_some() => typed_ctas.unwrap(),
        None if tokens.windows(2).any(|pair| {
            !pair[0].quoted && pair[0].text.eq_ignore_ascii_case("RANGE") && pair[1].text == "<"
        }) && !words.iter().any(|(_, _, kind)| *kind == "AS") =>
        {
            words.push((sql.len(), sql.len(), "END"));
            words.len() - 1
        }
        None if tokens
            .iter()
            .any(|token| !token.quoted && token.text.eq_ignore_ascii_case("GEOGRAPHY"))
            && !words.iter().any(|(_, _, kind)| *kind == "AS") =>
        {
            words.push((sql.len(), sql.len(), "END"));
            words.len() - 1
        }
        None if tokens
            .iter()
            .any(|token| !token.quoted && token.text.eq_ignore_ascii_case("VECTOR"))
            && !words.iter().any(|(_, _, kind)| *kind == "AS") =>
        {
            words.push((sql.len(), sql.len(), "END"));
            words.len() - 1
        }
        None if tokens.windows(2).any(|tokens| {
            !tokens[0].quoted
                && (tokens[0].text.eq_ignore_ascii_case("STRING")
                    || tokens[0].text.eq_ignore_ascii_case("BYTES")
                    || tokens[0].text.eq_ignore_ascii_case("NUMERIC")
                    || tokens[0].text.eq_ignore_ascii_case("DECIMAL")
                    || tokens[0].text.eq_ignore_ascii_case("BIGNUMERIC")
                    || tokens[0].text.eq_ignore_ascii_case("BIGDECIMAL"))
                && tokens[1].text == "("
        }) && !words.iter().any(|(_, _, kind)| *kind == "AS") =>
        {
            words.push((sql.len(), sql.len(), "END"));
            words.len() - 1
        }
        None => return Ok(false),
    };
    if words.iter().take(first).any(|(_, _, kind)| *kind == "AS") {
        return Ok(false);
    }
    let mut i = 1;
    let replace = keyword(i, "OR") && keyword(i + 1, "REPLACE");
    if replace {
        i += 2;
    }
    if !keyword(i, "TABLE") {
        return Err(invalid("partitioning requires CREATE TABLE"));
    }
    i += 1;
    let if_not_exists = keyword(i, "IF") && keyword(i + 1, "NOT") && keyword(i + 2, "EXISTS");
    if if_not_exists {
        i += 3;
    }
    let name_token = tokens.get(i).ok_or_else(|| invalid("invalid table name"))?;
    let name_start = name_token.start;
    let mut name_end = name_token.end;
    if !name_token.quoted {
        while tokens.get(i + 1).is_some_and(|t| t.text == ".") && tokens.get(i + 2).is_some() {
            i += 2;
            name_end = tokens[i].end;
        }
    }
    let name = sql[name_start..name_end].trim_matches('`');
    let parts: Vec<_> = name.split('.').collect();
    let (p, d, t) = match parts.as_slice() {
        [p, d, t] => (*p, *d, *t),
        [d, t] => (project, *d, *t),
        [t] => (
            project,
            default.ok_or_else(|| invalid("default dataset required"))?,
            *t,
        ),
        _ => return Err(invalid("invalid table name")),
    };
    if p.is_empty() || d.is_empty() || t.is_empty() {
        return Err(invalid("invalid table name"));
    }
    let mut partition = None;
    let mut clustering = None;
    let mut query_start = None;
    for (idx, (_, end, kind)) in words.iter().enumerate().skip(first) {
        if *kind == "AS" {
            query_start = Some(*end);
            break;
        }
        let next = words.get(idx + 1).map_or(sql.len(), |x| x.0);
        let value = tokens
            .iter()
            .filter(|t| t.start >= *end && t.end <= next && t.text != ";")
            .map(|t| &sql[t.start..t.end])
            .collect::<String>();
        match *kind {
            "PARTITION BY" if partition.is_none() && clustering.is_none() => {
                partition = Some(value)
            }
            "CLUSTER BY" if clustering.is_none() => clustering = Some(value),
            "END" => {}
            _ => return Err(invalid("duplicate partition or cluster clause")),
        }
    }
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
    let mut keys = Vec::new();
    let partition_type = partition_metadata(&mut resource, partition.as_deref(), &mut keys)?;
    if query_start.is_some() && partition.is_some() && partition_type.is_none() {
        return Err(invalid("ingestion-time partitioning does not support CTAS"));
    }
    if !fields.is_empty() {
        resource["clustering"] = json!({"fields":fields});
    }
    let mut ddl_sql = sql[..words[first].0].to_owned();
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
            && !token.quoted
            && token.text.eq_ignore_ascii_case("VECTOR")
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
            && ["NUMERIC", "DECIMAL"]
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
            return Err(invalid("parameterized nested decimal DDL is unsupported"));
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
        if !token.quoted
            && ["BIGNUMERIC", "BIGDECIMAL"]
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
            return Err(invalid("parameterized BIGNUMERIC is unsupported"));
        }
        if depth == 1
            && !token.quoted
            && token.text.eq_ignore_ascii_case("RANGE")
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
            && !token.quoted
            && token.text.eq_ignore_ascii_case("GEOGRAPHY")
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
            && !token.quoted
            && token.text.eq_ignore_ascii_case("BYTES")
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
    let (mut native, mut values) = bind_sql(project, default, &ddl_sql, config)?;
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
        let (query, params) = bind_sql(project, default, &sql[start..end], config)?;
        if typed_ctas.is_some() && partition.is_none() && fields.is_empty() {
            insert = Some((query, params));
        } else {
            // Sort after LIMIT so row-group pruning doesn't change which rows are materialized.
            keys.extend(fields.iter().map(|name| googlesql::ident(name)));
            let order = keys.join(", ");
            deferred_query = Some((query, params, order));
        }
    }
    let db = engine.lock()?;
    if let Some((query, params, order)) = deferred_query {
        let query =
            crate::union_struct::rewrite(&db, &query, &params, engine.cancellation.as_deref())?
                .unwrap_or(query);
        native.push_str(&format!("\nAS SELECT * FROM ({query}\n) ORDER BY {order}"));
        values.extend(params);
    }
    if let Some((query, params)) = &mut insert {
        if let Some(rewritten) =
            crate::union_struct::rewrite(&db, query, params, engine.cancellation.as_deref())?
        {
            *query = rewritten;
        }
        *query = format!("INSERT INTO {} {query}", tbl(p, d, t));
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
    let native = crate::wildcard::expand(&db, native)?;
    transaction(&db, || {
        db.execute(&native, duckdb::params_from_iter(values.iter()))
            .map_err(|e| {
                crate::diagnostics::query(
                    e,
                    Some(sql),
                    project,
                    default,
                    config["location"].as_str().unwrap_or("US"),
                )
            })?;
        if let Some((query, params)) = &insert {
            let query = crate::wildcard::expand(&db, query.clone())?;
            db.execute(&query, duckdb::params_from_iter(params.iter()))
                .map_err(|e| {
                    crate::diagnostics::query(
                        e,
                        Some(sql),
                        project,
                        default,
                        config["location"].as_str().unwrap_or("US"),
                    )
                })?;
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
        catalog::set_resource(&db, p, d, t, false, &resource)
    })?;
    Ok(true)
}
