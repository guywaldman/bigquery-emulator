#![no_std]
extern crate alloc;
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
pub fn ns(p: &str, d: &str) -> String {
    fn hex(s: &str) -> String {
        s.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }
    format!("bq_{}_{}", hex(p), hex(d))
}
pub fn tbl(p: &str, d: &str, t: &str) -> String {
    format!("{}.{}", ident(&ns(p, d)), ident(t))
}
#[derive(Debug, PartialEq, Eq)]
pub enum Parameter {
    Named(String),
    Positional(usize),
}
pub fn translate(
    project: &str,
    default: Option<&str>,
    sql: &str,
) -> Result<(String, Vec<Parameter>), &'static str> {
    let rewritten = rewrite_functions(sql, 0)?;
    let chars: Vec<char> = rewritten.chars().collect();
    let mut out = String::new();
    let mut params = Vec::new();
    let mut i = 0;
    let mut table = false;
    let mut ctes: Vec<String> = Vec::new();
    let mut cte_next = false;
    let mut cte_depth = None;
    let mut depth = 0usize;
    let mut positional = 0;
    let mut unnest_depth = None;
    let mut unnest_alias = false;
    let mut last_word = String::new();
    let mut merge = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '-' && chars.get(i + 1) == Some(&'-') || c == '#' {
            while i < chars.len() {
                let ch = chars[i];
                out.push(ch);
                i += 1;
                if ch == '\n' {
                    break;
                }
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            out.push_str("/*");
            i += 2;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    out.push_str("*/");
                    i += 2;
                    closed = true;
                    break;
                }
                out.push(chars[i]);
                i += 1;
            }
            if !closed {
                return Err("unterminated comment");
            }
            continue;
        }
        if (c == 'r' || c == 'R') && matches!(chars.get(i + 1), Some('\'') | Some('"')) {
            i += 1;
            continue;
        }
        if c == '\'' || c == '"' || c == '`' {
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                i += 1;
                if ch == c {
                    if chars.get(i) == Some(&c) {
                        value.push(ch);
                        value.push(ch);
                        i += 1;
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    value.push(ch);
                    if ch == '\\' && i < chars.len() {
                        value.push(chars[i]);
                        i += 1;
                    }
                }
            }
            if !closed {
                return Err("unterminated quoted string or identifier");
            }
            if c == '`' {
                if table && chars.get(i) == Some(&'.') {
                    let start = i;
                    i += 1;
                    while i < chars.len()
                        && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '.')
                    {
                        i += 1;
                    }
                    value.extend(chars[start..i].iter());
                }
                if table || (value.contains('.') && chars.get(i) == Some(&'(')) {
                    out.push_str(&table_name(project, default, &value, &ctes));
                } else {
                    out.push_str(&ident(&value));
                }
            } else {
                out.push(c);
                out.push_str(&value);
                out.push(c);
            }
            table = false;
            continue;
        }
        if c == '@' || c == '?' {
            i += 1;
            if c == '@' {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                if start == i {
                    return Err("invalid named parameter");
                }
                params.push(Parameter::Named(chars[start..i].iter().collect()));
            } else {
                params.push(Parameter::Positional(positional));
                positional += 1;
            }
            out.push('?');
            table = false;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric()
                    || chars[i] == '_'
                    || chars[i] == '.'
                    || (table && chars[i] == '-'))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let upper = word.to_ascii_uppercase();
            if table && matches!(upper.as_str(), "IF" | "NOT" | "EXISTS" | "ONLY") {
                out.push_str(&word);
                last_word = upper;
                continue;
            }
            let prior = core::mem::replace(&mut last_word, upper.clone());
            if upper == "MERGE" {
                merge = true;
            }
            if unnest_alias
                && matches!(
                    upper.as_str(),
                    "WHERE"
                        | "JOIN"
                        | "CROSS"
                        | "LEFT"
                        | "RIGHT"
                        | "FULL"
                        | "INNER"
                        | "ON"
                        | "GROUP"
                        | "ORDER"
                        | "LIMIT"
                        | "QUALIFY"
                        | "HAVING"
                        | "UNION"
                )
            {
                unnest_alias = false;
            }
            if unnest_alias && upper != "AS" {
                out.push_str(&word);
                out.push('(');
                out.push_str(&ident(&word));
                out.push(')');
                unnest_alias = false;
                continue;
            }
            if upper == "UNNEST" && table {
                unnest_depth = Some(depth);
            }
            if cte_next {
                let mut j = i;
                while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                if chars.get(j).is_some_and(|c| *c == 'A' || *c == 'a')
                    && chars.get(j + 1).is_some_and(|c| *c == 'S' || *c == 's')
                {
                    ctes.push(word.clone());
                }
                cte_next = false;
            }
            if table {
                if chars.get(i) == Some(&'(') {
                    out.push_str(&word);
                } else {
                    out.push_str(&table_name(project, default, &word, &ctes));
                }
                table = false;
            } else if word.contains('.') && chars.get(i) == Some(&'(') {
                out.push_str(&table_name(project, default, &word, &ctes));
            } else {
                match upper.as_str() {
                    "INT64" => out.push_str("BIGINT"),
                    "FLOAT64" => out.push_str("DOUBLE"),
                    "SAFE_CAST" => out.push_str("TRY_CAST"),
                    "COUNTIF" => out.push_str("COUNT_IF"),
                    "GENERATE_ARRAY" => out.push_str("GENERATE_SERIES"),
                    "EXCEPT" if out.trim_end().ends_with('*') => out.push_str("EXCLUDE"),
                    _ => out.push_str(&word),
                };
                table = matches!(upper.as_str(), "FROM" | "JOIN" | "INTO" | "TABLE")
                    || (upper == "UPDATE" && prior != "THEN")
                    || (upper == "USING" && merge);
                if upper == "WITH" {
                    cte_next = true;
                    cte_depth = Some(depth);
                } else if upper == "SELECT" && cte_depth == Some(depth) {
                    cte_depth = None;
                }
            }
            continue;
        }
        out.push(c);
        i += 1;
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth = depth.saturating_sub(1);
            if unnest_depth == Some(depth) {
                unnest_depth = None;
                unnest_alias = true;
            }
        }
        if c == ',' && cte_depth == Some(depth) {
            cte_next = true;
        }
        if !c.is_whitespace() {
            if c != ')' {
                unnest_alias = false;
            }
            table = false;
        }
    }
    Ok((out, params))
}
fn table_name(project: &str, default: Option<&str>, name: &str, ctes: &[String]) -> String {
    let parts: Vec<_> = name.split('.').collect();
    let info = match parts.as_slice() {
        [dataset, info, view] if info.eq_ignore_ascii_case("INFORMATION_SCHEMA") => {
            Some((project, *dataset, *view))
        }
        [project, dataset, info, view] if info.eq_ignore_ascii_case("INFORMATION_SCHEMA") => {
            Some((*project, *dataset, *view))
        }
        _ => None,
    };
    if let Some((project, dataset, view)) = info {
        let literal = |s: &str| format!("'{}'", s.replace('\'', "''"));
        let p = literal(project);
        if view.eq_ignore_ascii_case("SCHEMATA")
            && let Some((prefix, region)) = dataset.split_once('-')
            && prefix.eq_ignore_ascii_case("region")
        {
            let region = literal(&region.to_ascii_lowercase());
            return format!(
                "(SELECT project AS catalog_name, name AS schema_name, json_extract_string(resource, '$.location') AS location FROM bq_datasets WHERE project={p} AND lower(json_extract_string(resource, '$.location'))={region})"
            );
        }
        let d = literal(dataset);
        let encoded = literal(&ns(project, dataset));
        if view.eq_ignore_ascii_case("TABLES") {
            return format!(
                "(SELECT {p} AS table_catalog, {d} AS table_schema, table_name, table_type FROM information_schema.tables WHERE table_schema={encoded})"
            );
        }
        if view.eq_ignore_ascii_case("COLUMNS") {
            return format!(
                "(SELECT {p} AS table_catalog, {d} AS table_schema, table_name, column_name, ordinal_position, is_nullable, CASE WHEN data_type IN ('BIGINT','INTEGER','SMALLINT','TINYINT') THEN 'INT64' WHEN data_type='VARCHAR' THEN 'STRING' WHEN data_type='DOUBLE' THEN 'FLOAT64' WHEN data_type='BOOLEAN' THEN 'BOOL' ELSE data_type END AS data_type FROM information_schema.columns WHERE table_schema={encoded})"
            );
        }
        if view.eq_ignore_ascii_case("SCHEMATA") {
            return format!(
                "(SELECT {p} AS catalog_name, {d} AS schema_name FROM information_schema.schemata WHERE schema_name={encoded})"
            );
        }
    }
    match parts.as_slice() {
        [p, d, t] => tbl(p, d, t),
        [d, t] => tbl(project, d, t),
        [t] if default.is_some() && !ctes.iter().any(|c| c.eq_ignore_ascii_case(t)) => {
            tbl(project, default.unwrap(), t)
        }
        [t] => ident(t),
        _ => name.to_string(),
    }
}

fn rewrite_functions(sql: &str, depth: usize) -> Result<String, &'static str> {
    if depth > 64 {
        return Err("function nesting limit exceeded");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' || c == '`' {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 2;
                    continue;
                }
                if chars[i] == c {
                    i += 1;
                    if chars.get(i) == Some(&c) {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            out.extend(chars[start..i].iter());
            continue;
        }
        if c == '-' && chars.get(i + 1) == Some(&'-') || c == '#' {
            let start = i;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            out.extend(chars[start..i].iter());
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            let start = i;
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            if i + 1 >= chars.len() {
                return Err("unterminated comment");
            }
            i += 2;
            out.extend(chars[start..i].iter());
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            let upper = name.to_ascii_uppercase();
            let mut open = i;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if chars.get(open) == Some(&'(')
                && matches!(
                    upper.as_str(),
                    "SAFE_DIVIDE"
                        | "REGEXP_CONTAINS"
                        | "STRUCT"
                        | "DATE_DIFF"
                        | "FORMAT_DATE"
                        | "UNIX_SECONDS"
                        | "JSON_VALUE"
                        | "DATE_ADD"
                        | "DATE_SUB"
                        | "DATE_TRUNC"
                        | "PARSE_DATE"
                        | "UNIX_DATE"
                        | "DATE_FROM_UNIX_DATE"
                        | "TIMESTAMP_DIFF"
                        | "TIMESTAMP_SECONDS"
                        | "TIMESTAMP_MILLIS"
                        | "TIMESTAMP_MICROS"
                        | "UNIX_MILLIS"
                        | "UNIX_MICROS"
                        | "FORMAT_TIMESTAMP"
                        | "SAFE_ADD"
                        | "SAFE_MULTIPLY"
                        | "SAFE_SUBTRACT"
                        | "DIV"
                        | "JSON_EXTRACT_SCALAR"
                        | "TO_JSON_STRING"
                        | "REGEXP_REPLACE"
                        | "OFFSET"
                        | "SAFE_OFFSET"
                        | "ORDINAL"
                        | "SAFE_ORDINAL"
                )
            {
                if matches!(
                    upper.as_str(),
                    "OFFSET" | "SAFE_OFFSET" | "ORDINAL" | "SAFE_ORDINAL"
                ) && !out.trim_end().ends_with('[')
                {
                    out.push_str(&name);
                    continue;
                }
                let (args, end) = function_args(&chars, open)?;
                i = end;
                let args: Vec<String> = args
                    .iter()
                    .map(|s| rewrite_functions(s, depth + 1))
                    .collect::<Result<_, _>>()?;
                let value = match (upper.as_str(), args.as_slice()) {
                    ("SAFE_DIVIDE", [a, b]) => format!("TRY({a} / NULLIF({b}, 0))"),
                    ("SAFE_ADD", [a, b]) => format!("TRY({a} + {b})"),
                    ("SAFE_SUBTRACT", [a, b]) => format!("TRY({a} - {b})"),
                    ("SAFE_MULTIPLY", [a, b]) => format!("TRY({a} * {b})"),
                    ("DIV", [a, b]) => format!("CAST(trunc({a} / {b}) AS BIGINT)"),
                    ("OFFSET" | "SAFE_OFFSET", [n]) => {
                        format!("greatest({n} + 1, 0)")
                    }
                    ("ORDINAL" | "SAFE_ORDINAL", [n]) => {
                        format!("greatest({n}, 0)")
                    }
                    ("REGEXP_REPLACE", [value, pattern, replacement]) => {
                        format!("regexp_replace({value}, {pattern}, {replacement}, 'g')")
                    }
                    ("PARSE_DATE", [fmt, value]) => {
                        format!("CAST(strptime({value}, {fmt}) AS DATE)")
                    }
                    ("UNIX_DATE", [date]) => format!("date_diff('day', DATE '1970-01-01', {date})"),
                    ("DATE_FROM_UNIX_DATE", [days]) => {
                        format!("(DATE '1970-01-01' + CAST({days} AS INTEGER))")
                    }
                    ("UNIX_MILLIS", [value]) => format!("epoch_ms({value})"),
                    ("UNIX_MICROS", [value]) => format!("epoch_us({value})"),
                    ("TIMESTAMP_SECONDS", [value]) => {
                        format!("make_timestamp(CAST({value} AS BIGINT) * 1000000)")
                    }
                    ("TIMESTAMP_MILLIS", [value]) => format!("epoch_ms({value})"),
                    ("TIMESTAMP_MICROS", [value]) => format!("make_timestamp({value})"),
                    ("FORMAT_TIMESTAMP", [fmt, value]) => format!("strftime({value}, {fmt})"),
                    ("TO_JSON_STRING", [value]) => format!("CAST(to_json({value}) AS VARCHAR)"),
                    ("REGEXP_CONTAINS", [a, b]) => format!("regexp_matches({a}, {b})"),
                    ("FORMAT_DATE", [fmt, date]) => format!("strftime({date}, {fmt})"),
                    ("DATE_DIFF" | "TIMESTAMP_DIFF", [end, start, part]) => {
                        if !part
                            .trim()
                            .chars()
                            .all(|c| c.is_ascii_alphabetic() || c == '_')
                        {
                            return Err("unsupported DATE_DIFF part");
                        }
                        format!("date_diff('{}', {start}, {end})", part.trim())
                    }
                    ("DATE_ADD", [date, interval]) => {
                        format!("CAST(({date} + {interval}) AS DATE)")
                    }
                    ("DATE_SUB", [date, interval]) => {
                        format!("CAST(({date} - {interval}) AS DATE)")
                    }
                    ("DATE_TRUNC", [date, part]) => {
                        if !part
                            .trim()
                            .chars()
                            .all(|c| c.is_ascii_alphabetic() || c == '_')
                        {
                            return Err("unsupported DATE_TRUNC part");
                        }
                        format!("CAST(date_trunc('{}', {date}) AS DATE)", part.trim())
                    }
                    ("UNIX_SECONDS", [value]) => format!("CAST(floor(epoch({value})) AS BIGINT)"),
                    ("JSON_VALUE" | "JSON_EXTRACT_SCALAR", [value, path]) => {
                        format!("json_extract_string({value}, {path})")
                    }
                    ("STRUCT", fields) if !fields.is_empty() => {
                        let mut result = Vec::new();
                        for field in fields {
                            let lower = field.to_ascii_lowercase();
                            let Some((expr, alias)) = lower.rsplit_once(" as ") else {
                                return Err("STRUCT fields require aliases");
                            };
                            let name = field[field.len() - alias.len()..].trim();
                            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                                return Err("invalid STRUCT field name");
                            }
                            result.push(format!("{} := {}", name, &field[..expr.len()]));
                        }
                        format!("struct_pack({})", result.join(", "))
                    }
                    _ => return Err("invalid function arguments"),
                };
                out.push_str(&value);
                continue;
            }
            out.push_str(&name);
            continue;
        }
        out.push(c);
        i += 1;
    }
    Ok(out)
}
fn function_args(chars: &[char], open: usize) -> Result<(Vec<String>, usize), &'static str> {
    let mut args = Vec::new();
    let mut start = open + 1;
    let mut i = start;
    let mut depth = 0usize;
    let mut quote = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == '\\' && i + 1 < chars.len() {
                i += 2;
                continue;
            }
            if c == q {
                if chars.get(i + 1) == Some(&q) {
                    i += 2;
                    continue;
                }
                quote = None;
            }
        } else if c == '-' && chars.get(i + 1) == Some(&'-') || c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            if i + 1 >= chars.len() {
                return Err("unterminated comment");
            }
            i += 2;
            continue;
        } else if c == '\'' || c == '"' || c == '`' {
            quote = Some(c);
        } else if c == '(' || c == '[' {
            depth += 1;
        } else if c == ')' {
            if depth == 0 {
                let value: String = chars[start..i].iter().collect();
                if !value.trim().is_empty() {
                    args.push(value);
                }
                return Ok((args, i + 1));
            }
            depth -= 1;
        } else if c == ']' {
            depth = depth.saturating_sub(1);
        } else if c == ',' && depth == 0 {
            args.push(chars[start..i].iter().collect());
            start = i + 1;
        }
        i += 1;
    }
    Err("unterminated function call")
}

pub fn is_dml(mut sql: &str) -> bool {
    loop {
        sql = sql.trim_start();
        if let Some(rest) = sql.strip_prefix("--").or_else(|| sql.strip_prefix('#')) {
            sql = rest.split_once('\n').map_or("", |(_, rest)| rest);
        } else if let Some(rest) = sql.strip_prefix("/*") {
            sql = rest.split_once("*/").map_or("", |(_, rest)| rest);
        } else {
            break;
        }
    }
    let word = sql
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or("");
    ["INSERT", "UPDATE", "DELETE", "MERGE"]
        .iter()
        .any(|v| word.eq_ignore_ascii_case(v))
}
