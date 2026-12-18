#![no_std]
extern crate alloc;
use alloc::{
    collections::{BTreeMap, BTreeSet},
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
    translate_typed(project, default, sql, &|_| Ok(None))
}
pub fn translate_typed(
    project: &str,
    default: Option<&str>,
    sql: &str,
    parameter_type: &dyn Fn(&Parameter) -> Result<Option<String>, &'static str>,
) -> Result<(String, Vec<Parameter>), &'static str> {
    if let Some(index) = translate_index(project, default, sql)? {
        return Ok((index, Vec::new()));
    }
    let rewritten = rewrite_functions(sql, 0)?;
    let chars: Vec<char> = rewritten.chars().collect();
    let mut out = String::new();
    let mut params = Vec::new();
    let mut i = 0;
    let mut table = false;
    let mut ctes: Vec<(String, usize)> = Vec::new();
    let mut cte_names: BTreeMap<String, usize> = BTreeMap::new();
    let mut cte_next = false;
    let mut cte_count = 0usize;
    let mut cte_depth = Vec::new();
    let mut depth = 0usize;
    let mut positional = 0;
    let mut unnest_depth = None;
    let mut unnest_alias = false;
    let mut last_word = String::new();
    let mut merge = false;
    let mut from_depths = BTreeSet::new();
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
                if cte_next {
                    if follows_cte_as(&chars, i) {
                        let name = value.to_ascii_uppercase();
                        *cte_names.entry(name.clone()).or_default() += 1;
                        cte_count += 1;
                        if cte_count > 1024 {
                            return Err("CTE limit exceeded");
                        }
                        ctes.push((name, depth));
                    }
                    cte_next = false;
                }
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
                    out.push_str(&table_name(project, default, &value, &cte_names));
                } else {
                    out.push_str(&ident(&value));
                }
            } else if c == '"' {
                out.push('\'');
                out.push_str(
                    &value
                        .replace("\"\"", "\"")
                        .replace("\\\"", "\"")
                        .replace('\'', "''"),
                );
                out.push('\'');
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
            let parameter = if c == '@' {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                if start == i {
                    return Err("invalid named parameter");
                }
                Parameter::Named(chars[start..i].iter().collect())
            } else {
                let result = Parameter::Positional(positional);
                positional += 1;
                result
            };
            if let Some(typ) = parameter_type(&parameter)? {
                out.push_str(&format!("CAST(? AS {typ})"));
            } else {
                out.push('?');
            }
            params.push(parameter);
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
            if upper == "UNNEST"
                && (table || (from_depths.contains(&depth) && out.trim_end().ends_with(',')))
            {
                unnest_depth = Some(depth);
            }
            if upper == "FROM" {
                from_depths.insert(depth);
            }
            if matches!(
                upper.as_str(),
                "WHERE" | "GROUP" | "HAVING" | "QUALIFY" | "ORDER" | "LIMIT" | "UNION"
            ) {
                from_depths.remove(&depth);
            }
            if cte_next && upper != "RECURSIVE" {
                if follows_cte_as(&chars, i) {
                    let name = word.to_ascii_uppercase();
                    *cte_names.entry(name.clone()).or_default() += 1;
                    cte_count += 1;
                    if cte_count > 1024 {
                        return Err("CTE limit exceeded");
                    }
                    ctes.push((name, depth));
                }
                cte_next = false;
            }
            if table {
                if chars.get(i) == Some(&'(') {
                    out.push_str(&word);
                } else {
                    out.push_str(&table_name(project, default, &word, &cte_names));
                }
                table = false;
            } else if word.contains('.') && chars.get(i) == Some(&'(') {
                out.push_str(&table_name(project, default, &word, &cte_names));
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
                    cte_depth.push(depth);
                } else if upper == "SELECT" && cte_depth.last() == Some(&depth) {
                    cte_depth.pop();
                }
            }
            continue;
        }
        out.push(c);
        i += 1;
        if c == '(' {
            depth += 1;
            if depth > 512 {
                return Err("SQL nesting limit exceeded");
            }
        } else if c == ')' {
            depth = depth.saturating_sub(1);
            while ctes.last().is_some_and(|(_, level)| *level > depth) {
                let (name, _) = ctes.pop().unwrap();
                let count = cte_names.get_mut(&name).unwrap();
                *count -= 1;
                if *count == 0 {
                    cte_names.remove(&name);
                }
            }
            while cte_depth.last().is_some_and(|level| *level > depth) {
                cte_depth.pop();
            }
            while from_depths.last().is_some_and(|level| *level > depth) {
                from_depths.pop_last();
            }
            if unnest_depth == Some(depth) {
                unnest_depth = None;
                unnest_alias = true;
            }
        }
        if c == ',' && cte_depth.last() == Some(&depth) {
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
fn follows_cte_as(chars: &[char], mut i: usize) -> bool {
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    if chars.get(i) == Some(&'(') {
        i += 1;
        while chars.get(i).is_some_and(|c| *c != ')') {
            i += 1;
        }
        if chars.get(i) != Some(&')') {
            return false;
        }
        i += 1;
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
    }
    chars.get(i).is_some_and(|c| c.eq_ignore_ascii_case(&'a'))
        && chars
            .get(i + 1)
            .is_some_and(|c| c.eq_ignore_ascii_case(&'s'))
        && chars
            .get(i + 2)
            .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
}
fn table_name(
    project: &str,
    default: Option<&str>,
    name: &str,
    ctes: &BTreeMap<String, usize>,
) -> String {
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
        if view.eq_ignore_ascii_case("INDEXES") {
            return format!(
                "(SELECT {p} AS table_catalog, {d} AS table_schema, table_name, split_part(index_name, ':', 1) AS index_name, 'SEARCH' AS index_type, 'ACTIVE' AS index_status FROM duckdb_indexes() WHERE schema_name={encoded} AND contains(index_name, ':'))"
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
        [t] if default.is_some() && !ctes.contains_key(&t.to_ascii_uppercase()) => {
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
                        | "ST_ASGEOJSON"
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
                    ("ST_ASGEOJSON", [value]) => format!("CAST(ST_ASGEOJSON({value}) AS VARCHAR)"),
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

fn translate_index(
    project: &str,
    default: Option<&str>,
    sql: &str,
) -> Result<Option<String>, &'static str> {
    fn keyword<'a>(sql: &'a str, word: &str) -> Option<&'a str> {
        let (first, rest) = sql.split_at_checked(word.len())?;
        (first.eq_ignore_ascii_case(word) && rest.starts_with(char::is_whitespace))
            .then(|| rest.trim_start())
    }
    let input = sql.trim_start();
    let (create, rest) = if let Some(rest) = keyword(input, "CREATE") {
        (true, rest)
    } else if let Some(rest) = keyword(input, "DROP") {
        (false, rest)
    } else {
        return Ok(None);
    };
    let search = keyword(rest, "SEARCH");
    let Some(rest) = keyword(search.unwrap_or(rest), "INDEX") else {
        return Ok(None);
    };
    if !create && search.is_none() {
        return Ok(None);
    }
    let (guard, rest) = if let Some(rest) = keyword(rest, "IF") {
        let rest = if create {
            keyword(rest, "NOT").ok_or("expected IF NOT EXISTS")?
        } else {
            rest
        };
        (
            if create {
                "IF NOT EXISTS "
            } else {
                "IF EXISTS "
            },
            keyword(rest, "EXISTS").ok_or("expected EXISTS")?,
        )
    } else {
        ("", rest)
    };
    let (index, rest) = rest
        .split_once(char::is_whitespace)
        .ok_or("invalid index definition")?;
    let name = index.trim_matches('`');
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("invalid index name");
    }
    let rest = keyword(rest.trim_start(), "ON")
        .ok_or("index requires ON table")?
        .trim_end()
        .trim_end_matches(';')
        .trim_end();
    let (table, tail) = if let Some(rest) = rest.strip_prefix('`') {
        let end = rest.find('`').ok_or("unterminated table name")?;
        (&rest[..end], rest[end + 1..].trim())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '(')
            .unwrap_or(rest.len());
        (&rest[..end], rest[end..].trim())
    };
    let parts: Vec<_> = table.split('.').collect();
    let (p, d, t) = match parts.as_slice() {
        [p, d, t] => (*p, *d, *t),
        [d, t] => (project, *d, *t),
        [t] if default.is_some() => (project, default.unwrap(), *t),
        _ => return Err("index table requires a dataset"),
    };
    // DuckDB index names are schema-scoped, while search index names are table-scoped.
    let name = match search {
        Some(_) => ident(&format!("{name}:{t}")),
        None => ident(name),
    };
    if !create {
        if !tail.is_empty() {
            return Err("unsupported DROP SEARCH INDEX options");
        }
        return Ok(Some(format!(
            "DROP INDEX {guard}{}.{name}",
            ident(&ns(p, d))
        )));
    }
    if !tail.starts_with('(') || !tail.ends_with(')') {
        return Err("index requires explicit column list");
    }
    let columns = &tail[1..tail.len() - 1];
    let mut result = Vec::new();
    for col in columns.split(',') {
        let col = col.trim().trim_matches('`');
        if col.is_empty() || !col.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err("unsupported index column");
        }
        result.push(ident(col));
    }
    Ok(Some(format!(
        "CREATE INDEX {guard}{name} ON {} ({})",
        tbl(p, d, t),
        result.join(", ")
    )))
}
