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
    let rewritten = rewrite_bitwise(&rewritten, 0)?;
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
        if (c == 'b' || c == 'B') && matches!(chars.get(i + 1), Some('\'') | Some('"')) {
            out.push_str("BLOB ");
            i += 1;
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
            if c != '`'
                && out
                    .trim_end()
                    .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                    .next_back()
                    == Some("TIMESTAMPTZ")
                && let Some((_, fraction)) = value.split_once('.')
                && fraction.bytes().take_while(u8::is_ascii_digit).count() > 6
            {
                return Err("timestamp precision exceeds microseconds");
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
            if table && prior == "MERGE" && upper == "INTO" {
                continue;
            }
            if upper == "MERGE" {
                out.push_str("MERGE INTO");
                table = true;
                merge = true;
                continue;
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
                let mut next = i;
                while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                    next += 1;
                }
                if chars.get(next) != Some(&'(') {
                    out.push('(');
                    out.push_str(&ident(&word));
                    out.push(')');
                }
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
                    "TIMESTAMP" => out.push_str("TIMESTAMPTZ"),
                    "SAFE_CAST" => out.push_str("TRY_CAST"),
                    "COUNTIF" => out.push_str("COUNT_IF"),
                    "GENERATE_ARRAY" => out.push_str("GENERATE_SERIES"),
                    "EXCEPT" if out.trim_end().ends_with('*') => out.push_str("EXCLUDE"),
                    _ => out.push_str(&word),
                };
                table = (upper == "FROM" && prior != "DISTINCT")
                    || matches!(upper.as_str(), "JOIN" | "INTO" | "TABLE" | "VIEW")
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
        if matches!(c, '-' | '+') && out.ends_with(['=', '<', '>']) {
            out.push(' ');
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
    let max_output = sql
        .len()
        .saturating_mul(16)
        .saturating_add(4096)
        .min(16 * 1024 * 1024);
    let mut i = 0;
    while i < chars.len() {
        if out.len() > max_output {
            return Err("SQL rewrite expansion limit exceeded");
        }
        let c = chars[i];
        if c == '['
            && i > 0
            && !chars[i - 1].is_whitespace()
            && let Some(literal_start) = simple_operand_start(&out)
            && let Some(prefix) = out[..literal_start]
                .trim_end()
                .strip_suffix("JSON")
                .or_else(|| out[..literal_start].trim_end().strip_suffix("json"))
            && (prefix.is_empty()
                || prefix.ends_with(|c: char| !c.is_ascii_alphanumeric() && c != '_'))
            && let Some((index, end)) = subscript_content(&chars, i)
        {
            let json_start = prefix.len();
            let value = out[json_start..].trim().to_string();
            out.truncate(json_start);
            let index = rewrite_functions(&index, depth + 1)?;
            out.push_str(&format!("bq_internal.`json_subscript`({value}, {index})"));
            i = end;
            continue;
        }
        if c == '['
            && i > 0
            && !chars[i - 1].is_whitespace()
            && let Some((start, array_literal)) = subscript_operand(&out)
            && let Some((index, end)) = subscript_content(&chars, i)
        {
            let trimmed = index.trim();
            let mut method = None;
            let mut argument = trimmed;
            for name in ["SAFE_OFFSET", "SAFE_ORDINAL", "OFFSET", "ORDINAL"] {
                if trimmed
                    .get(..name.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name))
                    && trimmed
                        .get(name.len()..)
                        .is_some_and(|suffix| suffix.starts_with('('))
                    && trimmed.ends_with(')')
                {
                    method = Some(name.to_ascii_lowercase());
                    argument = &trimmed[name.len() + 1..trimmed.len() - 1];
                    break;
                }
            }
            let operand = &out[start..];
            if operand.starts_with("struct_pack(") && operand.ends_with(')') {
                if method
                    .as_deref()
                    .is_some_and(|method| method.starts_with("safe_"))
                {
                    return Err("SAFE struct subscripts are unsupported");
                }
                let index: usize = argument
                    .trim()
                    .parse()
                    .map_err(|_| "struct index must be a constant")?;
                let ordinal = if method.as_deref() == Some("ordinal") {
                    index.checked_sub(1).ok_or("struct index out of bounds")?
                } else {
                    index
                };
                let chars: Vec<char> = operand.chars().collect();
                let (fields, _) = function_args(&chars, "struct_pack".len())?;
                let field = fields.get(ordinal).ok_or("struct index out of bounds")?;
                let name = field
                    .split_once(":=")
                    .ok_or("invalid struct field")?
                    .0
                    .trim();
                let value = operand.to_string();
                out.truncate(start);
                out.push_str(&format!(
                    "struct_extract({value}, '{}')",
                    name.replace('\'', "''")
                ));
                i = end;
                continue;
            }
            if method.is_none() && array_literal && trimmed.parse::<i64>().is_ok() {
                method = Some("offset".into());
            }
            if let Some(method) = method {
                let array = out[start..].to_string();
                out.truncate(start);
                let index = rewrite_functions(argument, depth + 1)?;
                out.push_str(&format!("bq_internal.`array_{method}`({array}, {index})"));
                i = end;
                continue;
            }
        }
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
            if upper == "LIKE" {
                let quant_start = open;
                while chars.get(open).is_some_and(|c| c.is_ascii_alphabetic()) {
                    open += 1;
                }
                let quantifier: String = chars[quant_start..open].iter().collect();
                if matches!(
                    quantifier.to_ascii_uppercase().as_str(),
                    "ANY" | "SOME" | "ALL"
                ) {
                    while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                        open += 1;
                    }
                    let unnest = chars.get(open..open + 6).is_some_and(|part| {
                        part.iter()
                            .collect::<String>()
                            .eq_ignore_ascii_case("UNNEST")
                    });
                    if unnest {
                        open += 6;
                        while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                            open += 1;
                        }
                    }
                    if chars.get(open) != Some(&'(') {
                        return Err("invalid quantified LIKE patterns");
                    }
                    let (args, end) = function_args(&chars, open)?;
                    if unnest && args.len() != 1 {
                        return Err("invalid quantified LIKE patterns");
                    }
                    let patterns = if unnest {
                        rewrite_functions(&args[0], depth + 1)?
                    } else {
                        format!(
                            "[{}]",
                            args.iter()
                                .map(|a| rewrite_functions(a, depth + 1))
                                .collect::<Result<Vec<_>, _>>()?
                                .join(",")
                        )
                    };
                    let trimmed = out.trim_end();
                    let (before, negated) = if trimmed.len() >= 3
                        && trimmed
                            .get(trimmed.len() - 3..)
                            .is_some_and(|s| s.eq_ignore_ascii_case("NOT"))
                        && trimmed
                            .get(..trimmed.len() - 3)
                            .is_some_and(|s| s.ends_with(char::is_whitespace))
                    {
                        (trimmed[..trimmed.len() - 3].trim_end(), true)
                    } else {
                        (trimmed, false)
                    };
                    let start = simple_operand_start(before)
                        .ok_or("unsupported quantified LIKE expression")?;
                    if before[..start]
                        .trim_end()
                        .chars()
                        .next_back()
                        .is_some_and(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '|' | '&' | '^'))
                    {
                        return Err("unsupported quantified LIKE expression");
                    }
                    let value = before[start..].to_string();
                    out.truncate(start);
                    let comparison = if negated { "NOT LIKE" } else { "LIKE" };
                    let all = quantifier.eq_ignore_ascii_case("ALL");
                    let decisive = if all { "FALSE" } else { "TRUE" };
                    let fallback = if all { "TRUE" } else { "FALSE" };
                    out.push_str(&format!("(SELECT CASE WHEN count(*)=0 THEN {fallback} WHEN count_if(m IS {decisive})>0 THEN {decisive} WHEN count_if(m IS NULL)>0 THEN NULL ELSE {fallback} END FROM (SELECT {value} {comparison} pattern AS m FROM UNNEST({patterns}) AS bq_patterns(pattern)))"));
                    i = end;
                    continue;
                }
            }
            if matches!(upper.as_str(), "CAST" | "SAFE_CAST") && chars.get(open) == Some(&'(') {
                let (args, end) = function_args(&chars, open)?;
                if let [arg] = args.as_slice()
                    && let Some((before_type, typ)) = arg.trim().rsplit_once(char::is_whitespace)
                    && typ.eq_ignore_ascii_case("BYTES")
                    && let Some((value, keyword)) =
                        before_type.trim_end().rsplit_once(char::is_whitespace)
                    && keyword.eq_ignore_ascii_case("AS")
                {
                    let value = rewrite_functions(value.trim(), depth + 1)?;
                    out.push_str(&format!("bq_internal.`to_bytes`({value})"));
                    i = end;
                    continue;
                }
            }
            if upper == "UNNEST"
                && chars.get(open) == Some(&'(')
                && out
                    .trim_end()
                    .split(|c: char| !c.is_ascii_alphabetic())
                    .next_back()
                    .is_some_and(|word| word.eq_ignore_ascii_case("IN"))
            {
                let (args, end) = function_args(&chars, open)?;
                if args.len() != 1 {
                    return Err("invalid UNNEST arguments");
                }
                let arg = rewrite_functions(&args[0], depth + 1)?;
                out.push_str(&format!("(SELECT UNNEST({arg}))"));
                i = end;
                continue;
            }
            if chars.get(open) == Some(&'(')
                && matches!(
                    upper.as_str(),
                    "SAFE_DIVIDE"
                        | "ST_ASGEOJSON"
                        | "REGEXP_CONTAINS"
                        | "STRUCT"
                        | "DATE_DIFF"
                        | "DATETIME_DIFF"
                        | "TO_HEX"
                        | "FORMAT_DATE"
                        | "UNIX_SECONDS"
                        | "JSON_VALUE"
                        | "JSON_QUERY"
                        | "LAX_INT64"
                        | "ARRAY_AGG"
                        | "STRING_AGG"
                        | "BYTE_LENGTH"
                        | "BIT_LENGTH"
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
                let mut next = end;
                while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                    next += 1;
                }
                let window = chars
                    .get(next..next + 4)
                    .is_some_and(|c| c.iter().collect::<String>().eq_ignore_ascii_case("OVER"))
                    && chars
                        .get(next + 4)
                        .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_');
                let args: Vec<String> = args
                    .iter()
                    .map(|s| rewrite_functions(s, depth + 1))
                    .collect::<Result<_, _>>()?;
                let value = match (upper.as_str(), args.as_slice()) {
                    ("BYTE_LENGTH", [value]) => format!("bq_internal.`byte_length`({value})"),
                    ("BIT_LENGTH", [value]) => format!("(bq_internal.`byte_length`({value}) * 8)"),
                    ("TO_HEX", [value]) => format!("lower(hex({value}))"),
                    ("SAFE_DIVIDE", [a, b]) => format!("TRY(main.`/`({a}, NULLIF({b}, 0)))"),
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
                    (
                        unit @ ("TIMESTAMP_SECONDS" | "TIMESTAMP_MILLIS" | "TIMESTAMP_MICROS"),
                        [value],
                    ) => {
                        let scale = match unit {
                            "TIMESTAMP_SECONDS" => 1_000_000,
                            "TIMESTAMP_MILLIS" => 1_000,
                            _ => 1,
                        };
                        format!(
                            "CAST(CAST(make_timestamp(CAST({value} AS BIGINT) * {scale}) AS VARCHAR) || '+00' AS TIMESTAMPTZ)"
                        )
                    }
                    ("FORMAT_TIMESTAMP", [fmt, value]) => {
                        format!("strftime(make_timestamp(epoch_us({value})), {fmt})")
                    }
                    ("TO_JSON_STRING", [value]) => format!("CAST(to_json({value}) AS VARCHAR)"),
                    ("REGEXP_CONTAINS", [a, b]) => format!("regexp_matches({a}, {b})"),
                    ("FORMAT_DATE", [fmt, date]) => format!("strftime({date}, {fmt})"),
                    ("DATE_DIFF" | "DATETIME_DIFF", [end, start, part]) => {
                        if let Some(offset) = week_offset(part) {
                            let start = week_start(start, offset);
                            let end = week_start(end, offset);
                            format!("(date_diff('day', {start}, {end}) // 7)")
                        } else {
                            let part = date_part(part)?;
                            format!("date_diff('{part}', {start}, {end})")
                        }
                    }
                    ("TIMESTAMP_DIFF", [end, start, part]) => {
                        let divisor = match part.trim().to_ascii_uppercase().as_str() {
                            "MICROSECOND" => 1_i64,
                            "MILLISECOND" => 1_000,
                            "SECOND" => 1_000_000,
                            "MINUTE" => 60_000_000,
                            "HOUR" => 3_600_000_000,
                            "DAY" => 86_400_000_000,
                            _ => return Err("unsupported TIMESTAMP_DIFF part"),
                        };
                        format!("((epoch_us({end}) - epoch_us({start})) // {divisor})")
                    }
                    ("DATE_ADD", [date, interval]) => {
                        format!("CAST(({date} + {}) AS DATE)", normalize_interval(interval))
                    }
                    ("DATE_SUB", [date, interval]) => {
                        format!("CAST(({date} - {}) AS DATE)", normalize_interval(interval))
                    }
                    ("DATE_TRUNC", [date, part]) => {
                        if let Some(offset) = week_offset(part) {
                            week_start(date, offset)
                        } else {
                            let part = date_part(part)?;
                            format!("CAST(date_trunc('{part}', {date}) AS DATE)")
                        }
                    }
                    ("UNIX_SECONDS", [value]) => format!(
                        "((epoch_us({value}) // 1000000) - CASE WHEN epoch_us({value}) < 0 AND epoch_us({value}) % 1000000 <> 0 THEN 1 ELSE 0 END)"
                    ),
                    ("JSON_VALUE" | "JSON_EXTRACT_SCALAR", [value, path]) => {
                        format!("bq_internal.`json_value`({value}, {path})")
                    }
                    ("JSON_QUERY", [value, path]) => {
                        format!("bq_internal.`json_query`({value}, {path})")
                    }
                    ("LAX_INT64", [value]) => format!("bq_internal.`lax_int64`({value})"),
                    ("ARRAY_AGG", [arg]) => {
                        let ignore = ignore_nulls(arg);
                        if window
                            && (ignore.is_some()
                                || starts_distinct(arg)
                                || arg.to_ascii_uppercase().contains(" ORDER BY "))
                        {
                            return Err("aggregate clauses are unsupported in window ARRAY_AGG");
                        }
                        if let Some((start, end)) = ignore {
                            let expression = arg[..start].trim();
                            let value = if starts_distinct(expression) {
                                expression[8..].trim_start()
                            } else {
                                expression
                            };
                            if value.is_empty() {
                                return Err("invalid ARRAY_AGG expression");
                            }
                            format!(
                                "list({expression} {}) FILTER (WHERE {value} IS NOT NULL)",
                                &arg[end..]
                            )
                        } else {
                            format!("list({arg})")
                        }
                    }
                    ("STRING_AGG", args) => {
                        if window && args.first().is_some_and(|arg| starts_distinct(arg)) {
                            return Err("DISTINCT is unsupported in window STRING_AGG");
                        }
                        format!("STRING_AGG({})", args.join(","))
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
    if out.len() > max_output {
        return Err("SQL rewrite expansion limit exceeded");
    }
    Ok(out)
}

fn date_part(part: &str) -> Result<&str, &'static str> {
    let part = part.trim();
    if part.is_empty() || !part.chars().all(|c| c.is_ascii_alphabetic() || c == '_') {
        return Err("unsupported date part");
    }
    Ok(part)
}
fn week_offset(part: &str) -> Option<u8> {
    let part = part.trim().to_ascii_uppercase();
    let day = match part.as_str() {
        "WEEK" => "SUNDAY",
        "ISOWEEK" => "MONDAY",
        _ => part.strip_prefix("WEEK(")?.strip_suffix(')')?.trim(),
    };
    match day {
        "MONDAY" => Some(0),
        "TUESDAY" => Some(1),
        "WEDNESDAY" => Some(2),
        "THURSDAY" => Some(3),
        "FRIDAY" => Some(4),
        "SATURDAY" => Some(5),
        "SUNDAY" => Some(6),
        _ => None,
    }
}
fn week_start(value: &str, offset: u8) -> String {
    format!(
        "CAST(date_trunc('week', CAST({value} AS DATE) - INTERVAL '{offset} days') + INTERVAL '{offset} days' AS DATE)"
    )
}
fn starts_distinct(value: &str) -> bool {
    let value = value.trim_start();
    value
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("DISTINCT"))
        && value
            .get(8..)
            .is_some_and(|s| s.starts_with(char::is_whitespace))
}
fn ignore_nulls(input: &str) -> Option<(usize, usize)> {
    let chars: Vec<char> = input.chars().collect();
    let mut depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' || c == '`' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                } else if chars[i] == c {
                    i += 1;
                    if chars.get(i) == Some(&c) {
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if c == '(' || c == '[' {
            depth += 1;
        } else if c == ')' || c == ']' {
            depth = depth.saturating_sub(1);
        } else if depth == 0
            && (i == 0 || chars[i - 1].is_whitespace())
            && chars
                .get(i..i + 6)
                .is_some_and(|s| s.iter().collect::<String>().eq_ignore_ascii_case("IGNORE"))
        {
            let mut end = i + 6;
            if !chars.get(end).is_some_and(|c| c.is_whitespace()) {
                i += 1;
                continue;
            }
            while chars.get(end).is_some_and(|c| c.is_whitespace()) {
                end += 1;
            }
            if chars
                .get(end..end + 5)
                .is_some_and(|s| s.iter().collect::<String>().eq_ignore_ascii_case("NULLS"))
                && chars
                    .get(end + 5)
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
            {
                return Some((
                    chars[..i].iter().map(|c| c.len_utf8()).sum(),
                    chars[..end + 5].iter().map(|c| c.len_utf8()).sum(),
                ));
            }
        }
        i += 1;
    }
    None
}

fn simple_operand_start(out: &str) -> Option<usize> {
    let bytes = out.as_bytes();
    let quote = *bytes.last()?;
    if matches!(quote, b'\'' | b'"' | b'`') {
        let mut i = bytes.len() - 1;
        while i > 0 {
            i -= 1;
            if bytes[i] != quote {
                continue;
            }
            if i > 0 && bytes[i - 1] == quote {
                i -= 1;
                continue;
            }
            let mut slash = i;
            while slash > 0 && bytes[slash - 1] == b'\\' {
                slash -= 1;
            }
            if (i - slash).is_multiple_of(2) {
                return Some(i);
            }
        }
        return None;
    }
    subscript_operand(out).map(|v| v.0)
}
fn subscript_operand(out: &str) -> Option<(usize, bool)> {
    let end = out.len();
    let last = out.chars().next_back()?;
    if last == ']' || last == ')' {
        let open = if last == ']' { '[' } else { '(' };
        let mut depth = 0usize;
        for (pos, c) in out.char_indices().rev() {
            if c == last {
                depth += 1;
            } else if c == open {
                depth -= 1;
                if depth == 0 {
                    if last == ']' {
                        return Some((pos, true));
                    }
                    let mut start = pos;
                    while start > 0 {
                        let (p, c) = out[..start].char_indices().next_back().unwrap();
                        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                            start = p;
                        } else {
                            break;
                        }
                    }
                    return Some((start, false));
                }
            }
        }
        None
    } else if last.is_ascii_alphanumeric() || last == '_' {
        let mut start = end;
        while start > 0 {
            let (p, c) = out[..start].char_indices().next_back().unwrap();
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '@' {
                start = p;
            } else {
                break;
            }
        }
        Some((start, false))
    } else {
        None
    }
}
fn subscript_content(chars: &[char], open: usize) -> Option<(String, usize)> {
    let mut depth = 1;
    let mut quote = None;
    let mut i = open + 1;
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
        } else if c == '\'' || c == '"' || c == '`' {
            quote = Some(c);
        } else if c == '[' {
            depth += 1;
        } else if c == ']' {
            depth -= 1;
            if depth == 0 {
                return Some((chars[open + 1..i].iter().collect(), i + 1));
            }
        }
        i += 1;
    }
    None
}

fn rewrite_bitwise(sql: &str, depth: usize) -> Result<String, &'static str> {
    if !sql.bytes().any(|b| matches!(b, b'&' | b'|' | b'^')) {
        return Ok(sql.to_string());
    }
    if depth > 128 {
        return Err("bitwise expression nesting limit exceeded");
    }
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut part = String::new();
    let mut parts = Vec::new();
    let mut ops = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' || c == '`' {
            let start = i;
            i += 1;
            let mut closed = false;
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
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err("unterminated quoted string or identifier");
            }
            part.extend(chars[start..i].iter());
            continue;
        }
        if c == '-' && chars.get(i + 1) == Some(&'-') || c == '#' {
            let start = i;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            part.extend(chars[start..i].iter());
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
            part.extend(chars[start..i].iter());
            continue;
        }
        if c == '(' || c == '[' {
            let close = if c == '(' { ')' } else { ']' };
            let start = i + 1;
            let mut j = start;
            let mut level = 1usize;
            let mut quote = None;
            while j < chars.len() {
                let ch = chars[j];
                if let Some(q) = quote {
                    if ch == '\\' && j + 1 < chars.len() {
                        j += 2;
                        continue;
                    }
                    if ch == q {
                        if chars.get(j + 1) == Some(&q) {
                            j += 2;
                            continue;
                        }
                        quote = None;
                    }
                } else if ch == '-' && chars.get(j + 1) == Some(&'-') || ch == '#' {
                    while j < chars.len() && chars[j] != '\n' {
                        j += 1;
                    }
                    continue;
                } else if ch == '/' && chars.get(j + 1) == Some(&'*') {
                    j += 2;
                    while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                        j += 1;
                    }
                    if j + 1 >= chars.len() {
                        return Err("unterminated comment");
                    }
                    j += 2;
                    continue;
                } else if ch == '\'' || ch == '"' || ch == '`' {
                    quote = Some(ch);
                } else if ch == c {
                    level += 1;
                } else if ch == close {
                    level -= 1;
                    if level == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if level != 0 {
                return Err("unterminated grouping");
            }
            let inner: String = chars[start..j].iter().collect();
            part.push(c);
            part.push_str(&rewrite_bitwise(&inner, depth + 1)?);
            part.push(close);
            i = j + 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '.')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if matches!(
                word.to_ascii_uppercase().as_str(),
                "SELECT"
                    | "FROM"
                    | "WHERE"
                    | "AS"
                    | "AND"
                    | "OR"
                    | "NOT"
                    | "IN"
                    | "LIKE"
                    | "BETWEEN"
                    | "IS"
                    | "WHEN"
                    | "THEN"
                    | "ELSE"
                    | "END"
                    | "HAVING"
                    | "QUALIFY"
                    | "ON"
                    | "BY"
                    | "LIMIT"
                    | "OFFSET"
                    | "JOIN"
                    | "USING"
                    | "VALUES"
                    | "SET"
                    | "RETURNING"
                    | "UNION"
            ) {
                flush_bitwise(&mut out, &mut part, &mut parts, &mut ops)?;
                out.push_str(&word);
            } else {
                part.push_str(&word);
            }
            continue;
        }
        if c == '|' && chars.get(i + 1) == Some(&'|') {
            part.push_str("||");
            i += 2;
            continue;
        }
        if matches!(c, '|' | '^' | '&') {
            parts.push(core::mem::take(&mut part));
            ops.push(c);
            i += 1;
            continue;
        }
        if matches!(c, ',' | ';' | '=' | '!' | '<' | '>') {
            if (c == '<' || c == '>') && chars.get(i + 1) == Some(&c) {
                part.push(c);
                part.push(c);
                i += 2;
                continue;
            }
            flush_bitwise(&mut out, &mut part, &mut parts, &mut ops)?;
            out.push(c);
            i += 1;
            continue;
        }
        part.push(c);
        i += 1;
    }
    flush_bitwise(&mut out, &mut part, &mut parts, &mut ops)?;
    Ok(out)
}
fn flush_bitwise(
    out: &mut String,
    part: &mut String,
    parts: &mut Vec<String>,
    ops: &mut Vec<char>,
) -> Result<(), &'static str> {
    if ops.is_empty() {
        out.push_str(part);
        part.clear();
        return Ok(());
    }
    parts.push(core::mem::take(part));
    if parts.iter().any(|p| p.trim().is_empty()) {
        return Err("invalid bitwise expression");
    }
    let mut opens = alloc::vec![0u8; parts.len()];
    let mut closes = alloc::vec![0u8; parts.len()];
    let mut i = 0;
    while i < ops.len() {
        if ops[i] == '&' {
            let start = i;
            while i < ops.len() && ops[i] == '&' {
                i += 1;
            }
            opens[start] += 1;
            closes[i] += 1;
        } else {
            i += 1;
        }
    }
    i = 0;
    while i < ops.len() {
        let start = i;
        let mut has_xor = false;
        while i < ops.len() && ops[i] != '|' {
            has_xor |= ops[i] == '^';
            i += 1;
        }
        if has_xor {
            opens[start] += 1;
            closes[i] += 1;
        }
        if i < ops.len() {
            i += 1;
        }
    }
    for (i, value) in parts.drain(..).enumerate() {
        for _ in 0..opens[i] {
            out.push('(');
        }
        out.push('(');
        out.push_str(&value);
        out.push(')');
        for _ in 0..closes[i] {
            out.push(')');
        }
        if let Some(op) = ops.get(i) {
            out.push(' ');
            out.push(*op);
            out.push(' ');
        }
    }
    ops.clear();
    Ok(())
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

fn normalize_interval(interval: &str) -> String {
    let trimmed = interval.trim();
    if let Some((keyword, rest)) = trimmed.split_once(char::is_whitespace)
        && keyword.eq_ignore_ascii_case("INTERVAL")
        && let Some(rest) = rest.trim_start().strip_prefix('-')
        && !rest.starts_with('-')
    {
        format!("- INTERVAL {}", rest.trim_start())
    } else {
        trimmed.to_string()
    }
}
