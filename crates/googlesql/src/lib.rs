#![no_std]
extern crate alloc;
#[cfg(feature = "std")]
extern crate std;
mod aggregate_filter;
mod aggregate_order;
mod align;
mod arithmetic;
mod array_group;
mod array_reduce;
mod array_search;
mod array_struct;
mod array_zip;
mod bitwise;
mod cancellation;
#[cfg(feature = "collation")]
mod collated_order;
mod collated_unnest;
mod hop_tumble;
mod time_zone;
#[cfg(feature = "std")]
pub use time_zone::{with_session_time_zone, with_time_zone};
mod coercion;
mod comparisons;
mod forward_cte;
mod functions;
mod gap_fill;
mod group_alias;
mod group_all;
mod group_rows;
mod grouping_ordinals;
mod grouping_projection;
mod handler_scope;
mod implicit_correlated_unnest;
mod interval_expression;
mod lexer;
mod literals;
mod match_recognize;
mod multi_level;
mod offset_ident;
mod pipe;
mod pipe_if;
mod pivot_names;
mod quantified;
mod query_blocks;
mod range_sessionize;
mod recursive_sets;
mod sample_weight;
mod stat_aggregation;
mod struct_star;
mod unnest_join;
mod unpivot;
mod unsigned_params;
mod value_table;
mod window_order;
mod window_range;
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec::Vec,
};
#[cfg(feature = "std")]
pub use cancellation::with_cancellation;
use lexer::{function_args, skip_comment, skip_quoted, subscript_content};

pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
pub fn ns(p: &str, d: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut name = String::with_capacity(4 + 2 * (p.len() + d.len()));
    name.push_str("bq_");
    for (i, part) in [p, d].iter().enumerate() {
        if i != 0 {
            name.push('_');
        }
        for byte in part.bytes() {
            name.push(HEX[(byte >> 4) as usize] as char);
            name.push(HEX[(byte & 15) as usize] as char);
        }
    }
    name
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

fn rewrite_aliases(sql: &str) -> Result<alloc::borrow::Cow<'_, str>, &'static str> {
    let qualified = group_alias::qualify(sql)?;
    let having = group_alias::having(&qualified)?;
    let rewritten = group_alias::rewrite(&having)?;
    let temporal = group_alias::temporal_aliases(&rewritten)?;
    if matches!(qualified, alloc::borrow::Cow::Borrowed(_))
        && matches!(having, alloc::borrow::Cow::Borrowed(_))
        && matches!(rewritten, alloc::borrow::Cow::Borrowed(_))
        && matches!(temporal, alloc::borrow::Cow::Borrowed(_))
    {
        Ok(alloc::borrow::Cow::Borrowed(sql))
    } else {
        Ok(alloc::borrow::Cow::Owned(temporal.into_owned()))
    }
}
/// Translates SQL and records parameter order, using the supplied parameter types.
pub fn translate_typed(
    project: &str,
    default: Option<&str>,
    sql: &str,
    parameter_type: &dyn Fn(&Parameter) -> Result<Option<String>, &'static str>,
) -> Result<(String, Vec<Parameter>), &'static str> {
    cancellation::check()?;
    let sql = literals::normalize_triple(sql)?;
    let sql = sql.as_ref();
    let cleaned;
    let sql = if sql.as_bytes().windows(4).enumerate().any(|(i, word)| {
        word.eq_ignore_ascii_case(b"WITH")
            && sql.as_bytes()[i + 4..]
                .iter()
                .find(|c| !c.is_ascii_whitespace())
                == Some(&b'(')
    }) {
        cleaned = strip_expression_comments(sql)?;
        cleaned.as_str()
    } else {
        sql
    };
    if let Some(index) = translate_index(project, default, sql)? {
        return Ok((index, Vec::new()));
    }
    let statement = sql.trim_start();
    let create_table = [
        "CREATE TABLE ",
        "CREATE OR REPLACE TABLE ",
        "CREATE TEMP TABLE ",
        "CREATE TEMPORARY TABLE ",
    ]
    .iter()
    .any(|prefix| {
        statement
            .get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    });
    let sql = query_blocks::rewrite(sql, multi_level::rewrite)?;
    let sql = query_blocks::rewrite(&sql, struct_star::rewrite)?;
    let sql = group_rows::rewrite_scoped(&sql)?;
    let sql = query_blocks::rewrite(&sql, rewrite_aliases)?;
    let sql = grouping_ordinals::rewrite(&sql)?;
    let sql = query_blocks::rewrite(&sql, grouping_projection::rewrite)?;
    let sql = group_all::rewrite(&sql)?;
    let sql = if sql
        .as_bytes()
        .windows(5)
        .any(|w| w.eq_ignore_ascii_case(b"ALIGN"))
    {
        query_blocks::rewrite(&sql, align::rewrite)?
    } else {
        alloc::borrow::Cow::Borrowed(sql.as_ref())
    };
    let sql = gap_fill::rewrite(&sql)?;
    let sql = range_sessionize::rewrite(&sql)?;
    let sql = hop_tumble::rewrite(&sql)?;
    let sql = match_recognize::rewrite(&sql)?;
    let sql = pipe::rewrite(&sql)?;
    let sql = sample_weight::rewrite(&sql)?;
    let sql = implicit_correlated_unnest::rewrite(&sql)?;
    let sql = query_blocks::rewrite(&sql, unnest_join::rewrite)?;
    let sql = offset_ident::rewrite(&sql)?;
    let sql = pivot_names::rewrite(&sql)?;
    let sql = unpivot::rewrite(&sql)?;
    cancellation::check()?;
    let sql = window_range::rewrite(&sql)?;
    #[cfg(feature = "collation")]
    let sql = collated_order::rewrite(&sql)?;
    let sql = window_order::rewrite(&sql)?;
    let sql = query_blocks::rewrite(&sql, collated_unnest::rewrite)?;
    let sql = quantified::rewrite(&sql)?;
    cancellation::check()?;
    let sql = recursive_sets::rewrite(&sql)?;
    cancellation::check()?;
    let sql = unsigned_params::rewrite(&sql, parameter_type)?;
    let sql = coercion::rewrite(&sql)?;
    cancellation::check()?;
    let (sql, numbered_parameters) = literals::type_numbers(&sql)?;
    let sql = forward_cte::rewrite(&sql)?;
    let sql = aggregate_filter::rewrite(&sql)?;
    let rewritten = rewrite_functions(&sql, 0)?;
    cancellation::check()?;
    let rewritten = comparisons::rewrite(rewritten)?;
    cancellation::check()?;
    let rewritten = bitwise::rewrite(&rewritten, 0)?;
    let chars: Vec<char> = rewritten.chars().collect();
    let mut out = String::new();
    let default_time_zone = time_zone::sql();
    let mut params = Vec::new();
    let mut i = 0;
    let mut next_cancel_check = 0;
    let mut table = false;
    let mut ctes: Vec<(String, usize)> = Vec::new();
    let mut cte_names: BTreeMap<String, usize> = BTreeMap::new();
    let mut cte_next = false;
    let mut cte_count = 0usize;
    let mut cte_depth = Vec::new();
    let mut depth = 0usize;
    let mut unnest_depth = None;
    let mut unnest_alias = false;
    let mut last_word = String::new();
    let mut merge = false;
    let mut raw_string = false;
    let mut bytes_string = false;
    let mut from_depths = BTreeSet::new();
    let mut cast_depths = BTreeSet::new();
    while i < chars.len() {
        if i >= next_cancel_check {
            cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        let c = chars[i];
        if let Some(end) = skip_comment(&chars, i)? {
            if c == '#' {
                out.push_str("--");
                out.extend(chars[i + 1..end].iter());
            } else {
                out.extend(chars[i..end].iter());
            }
            i = end;
            continue;
        }
        if ((c.eq_ignore_ascii_case(&'b')
            && chars
                .get(i + 1)
                .is_some_and(|c| c.eq_ignore_ascii_case(&'r')))
            || (c.eq_ignore_ascii_case(&'r')
                && chars
                    .get(i + 1)
                    .is_some_and(|c| c.eq_ignore_ascii_case(&'b'))))
            && matches!(chars.get(i + 2), Some('\'') | Some('"'))
        {
            bytes_string = true;
            raw_string = true;
            i += 2;
            continue;
        }
        if (c == 'b' || c == 'B') && matches!(chars.get(i + 1), Some('\'') | Some('"')) {
            bytes_string = true;
            i += 1;
            continue;
        }
        if (c == 'r' || c == 'R') && matches!(chars.get(i + 1), Some('\'') | Some('"')) {
            raw_string = true;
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
            } else if bytes_string {
                use core::fmt::Write;
                let bytes = literals::decode_bytes(&value, c, raw_string)?;
                out.push_str("from_hex('");
                for byte in bytes {
                    write!(out, "{byte:02x}").map_err(|_| "invalid bytes literal")?;
                }
                out.push_str("')");
            } else {
                let decoded = literals::decode_string(&value, c, raw_string)?;
                let literal = if decoded.contains('\0') {
                    use core::fmt::Write;
                    let mut hex = String::with_capacity(decoded.len() * 2);
                    for byte in decoded.bytes() {
                        write!(hex, "{byte:02x}").map_err(|_| "invalid string literal")?;
                    }
                    format!("decode(from_hex('{hex}'))")
                } else {
                    format!("'{}'", decoded.replace('\'', "''"))
                };
                if let Some(zone) = default_time_zone.as_ref()
                    && out.trim_end().ends_with("TIMESTAMPTZ")
                {
                    let end = out.trim_end().len() - "TIMESTAMPTZ".len();
                    out.truncate(end);
                    out.push_str(&timestamp_from_micros(&format!(
                        "bq_parse_timestamp_zone({literal}, {zone})"
                    )));
                } else {
                    out.push_str(&literal);
                }
            }
            raw_string = false;
            bytes_string = false;
            table = false;
            continue;
        }
        if c == '@' {
            if chars.get(i + 1) == Some(&'@') {
                i += 2;
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                if !name.eq_ignore_ascii_case("time_zone") {
                    return Err("Unknown system variable");
                }
                out.push_str(default_time_zone.as_deref().unwrap_or("'UTC'"));
                table = false;
                continue;
            }
            i += 1;
            let name: String = if chars.get(i) == Some(&'`') {
                let end = skip_quoted(&chars, i).ok_or("invalid named parameter")?;
                let name: String = chars[i + 1..end - 1].iter().collect();
                let name = name.replace("\\`", "`");
                i = end;
                name
            } else {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                chars[start..i].iter().collect()
            };
            if name.is_empty() {
                return Err("invalid named parameter");
            }
            let parameter = if numbered_parameters {
                let index = name
                    .strip_prefix("__bq_positional_")
                    .and_then(|n| n.parse().ok())
                    .ok_or("invalid positional parameter")?;
                Parameter::Positional(index)
            } else {
                Parameter::Named(name)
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
            if upper == "NULL" {
                let mut next = i;
                loop {
                    while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                        next += 1;
                    }
                    if let Some(end) = skip_comment(&chars, next)? {
                        next = end;
                    } else {
                        break;
                    }
                }
                let prefix = out.trim_end();
                if (prefix.ends_with(['+', '-', '*', '/']) && !prefix.ends_with("*/"))
                    || matches!(chars.get(next), Some('+' | '-' | '*' | '/'))
                {
                    out.push_str("CAST(NULL AS BIGINT)");
                    continue;
                }
            }
            if table && matches!(upper.as_str(), "IF" | "NOT" | "EXISTS" | "ONLY") {
                out.push_str(&word);
                last_word = upper;
                continue;
            }
            let prior = core::mem::replace(&mut last_word, upper.clone());
            if table
                && matches!(
                    (prior.as_str(), upper.as_str()),
                    ("INSERT", "INTO") | ("DELETE", "FROM")
                )
            {
                continue;
            }
            if prior.is_empty() && matches!(upper.as_str(), "INSERT" | "DELETE") {
                out.push_str(if upper == "INSERT" {
                    "INSERT INTO"
                } else {
                    "DELETE FROM"
                });
                table = true;
                continue;
            }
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
                        | "TABLESAMPLE"
                )
            {
                unnest_alias = false;
            }
            if unnest_alias && upper == "WITH" {
                let mut next = i;
                while chars.get(next).is_some_and(|c| c.is_whitespace()) {
                    next += 1;
                }
                if chars.get(next..next + 10).is_some_and(|s| {
                    s.iter()
                        .collect::<String>()
                        .eq_ignore_ascii_case("ORDINALITY")
                }) {
                    out.push_str("WITH ORDINALITY");
                    i = next + 10;
                    unnest_alias = false;
                    continue;
                }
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
                if chars.get(i) == Some(&'(') && !(create_table && prior == "TABLE") {
                    out.push_str(&word);
                } else {
                    out.push_str(&table_name(project, default, &word, &cte_names));
                }
                table = false;
            } else if word.contains('.') && chars.get(i) == Some(&'(') {
                out.push_str(&table_name(project, default, &word, &cte_names));
            } else {
                match upper.as_str() {
                    "BIGNUMERIC" | "BIGDECIMAL" if create_table => {
                        out.push_str("STRUCT(__bq_bignumeric VARCHAR)")
                    }
                    "INT64" => out.push_str("BIGINT"),
                    "FLOAT64" => out.push_str("DOUBLE"),
                    "NUMERIC" | "DECIMAL"
                        if create_table
                            && !matches!(
                                chars[i..].iter().find(|c| !c.is_whitespace()),
                                Some('(' | '\'' | '"')
                            ) =>
                    {
                        out.push_str("DECIMAL(38,9)")
                    }
                    "TIMESTAMP"
                        if create_table
                            && prior != "AS"
                            && chars[i..]
                                .iter()
                                .copied()
                                .skip_while(|c| c.is_whitespace())
                                .take(4)
                                .eq(['(', '1', '2', ')']) =>
                    {
                        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
                            i += 1;
                        }
                        i += 4;
                        out.push_str("STRUCT(__bq_timestamp_picos HUGEINT)")
                    }
                    "TIMESTAMP"
                        if (create_table && prior != "AS")
                            || (prior == "AS"
                                && cast_depths.contains(&depth)
                                && chars[i..].iter().find(|c| !c.is_whitespace())
                                    == Some(&')'))
                            || matches!(
                                chars[i..].iter().find(|c| !c.is_whitespace()),
                                Some('\'' | '"')
                            ) =>
                    {
                        out.push_str("TIMESTAMPTZ")
                    }
                    "SAFE_CAST" => out.push_str("TRY_CAST"),
                    "CURRENT_DATE"
                        if default_time_zone.is_some()
                            && chars[i..].iter().find(|c| !c.is_whitespace()) != Some(&'(') =>
                    {
                        out.push_str(&format!(
                            "CAST(make_timestamp(bq_timezone_local(epoch_us(now()), {})) AS DATE)",
                            default_time_zone.as_ref().unwrap()
                        ));
                    }
                    "CURRENT_DATETIME"
                        if chars[i..].iter().find(|c| !c.is_whitespace()) != Some(&'(') =>
                    {
                        if let Some(zone) = &default_time_zone {
                            out.push_str(&format!(
                                "make_timestamp(bq_timezone_local(epoch_us(now()), {zone}))"
                            ));
                        } else {
                            out.push_str("make_timestamp(epoch_us(now()))")
                        }
                    }
                    "CURRENT_TIME"
                        if chars[i..].iter().find(|c| !c.is_whitespace()) != Some(&'(') =>
                    {
                        if let Some(zone) = &default_time_zone {
                            out.push_str(&format!("CAST(make_timestamp(bq_timezone_local(epoch_us(now()), {zone})) AS TIME)"));
                        } else {
                            out.push_str("CAST(make_timestamp(epoch_us(now())) AS TIME)")
                        }
                    }
                    "COUNTIF" => out.push_str("COUNT_IF"),
                    "GENERATE_ARRAY" => out.push_str("bq_internal.generate_array"),
                    "NEW_UUID" if chars[i..].iter().find(|c| !c.is_whitespace()) == Some(&'(') => {
                        out.push_str("main.uuid")
                    }
                    "EXCEPT" if out.trim_end().ends_with('*') => out.push_str("EXCLUDE"),
                    _ => out.push_str(&word),
                };
                let extract_from = upper == "FROM"
                    && out.rfind('(').is_some_and(|open| {
                        !out[open + 1..].contains(')')
                            && out[..open]
                                .trim_end()
                                .get(out[..open].trim_end().len().saturating_sub(7)..)
                                .is_some_and(|word| word.eq_ignore_ascii_case("EXTRACT"))
                    });
                table = (upper == "FROM" && prior != "DISTINCT" && !extract_from)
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
            if matches!(last_word.as_str(), "CAST" | "SAFE_CAST" | "TRY_CAST") {
                cast_depths.insert(depth);
            }
            if depth > 512 {
                return Err("SQL nesting limit exceeded");
            }
        } else if c == ')' {
            unnest_alias = false;
            cast_depths.remove(&depth);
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
    let out = query_blocks::rewrite_translated(&out, |sql| {
        Ok(alloc::borrow::Cow::Owned(arithmetic::rewrite(
            String::from(sql),
        )))
    })?
    .into_owned();
    cancellation::check()?;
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
                "(SELECT {p} AS table_catalog, {d} AS table_schema, table_name, split_part(index_name, ':', 1) AS index_name, 'SEARCH' AS index_type, 'ACTIVE' AS index_status FROM duckdb_indexes() WHERE schema_name={encoded} AND contains(index_name, ':') UNION ALL SELECT project, dataset, table_name, index_name, 'SEARCH', 'TEMPORARILY DISABLED' FROM bq_search_index_options WHERE project={p} AND dataset={d})"
            );
        }
        if view.eq_ignore_ascii_case("SEARCH_INDEXES") {
            return format!(
                "(SELECT {p} AS index_catalog, {d} AS index_schema, table_name, split_part(index_name, ':', 1) AS index_name, 'TEMPORARILY DISABLED' AS index_status FROM duckdb_indexes() WHERE schema_name={encoded} AND contains(index_name, ':') UNION ALL SELECT project, dataset, table_name, index_name, 'TEMPORARILY DISABLED' FROM bq_search_index_options WHERE project={p} AND dataset={d})"
            );
        }
        if view.eq_ignore_ascii_case("SEARCH_INDEX_OPTIONS") {
            return format!(
                "(SELECT {p} AS index_catalog, {d} AS index_schema, table_name, split_part(index_name, ':', 1) AS index_name, 'analyzer' AS option_name, 'STRING' AS option_type, 'LOG_ANALYZER' AS option_value FROM duckdb_indexes() WHERE schema_name={encoded} AND contains(index_name, ':') UNION ALL SELECT {p}, {d}, table_name, split_part(index_name, ':', 1), 'data_types', 'ARRAY<STRING>', '[\"STRING\"]' FROM duckdb_indexes() WHERE schema_name={encoded} AND contains(index_name, ':') UNION ALL SELECT project,dataset,table_name,index_name,'analyzer','STRING',json_extract_string(resource,'$.analyzer') FROM bq_search_index_options WHERE project={p} AND dataset={d} UNION ALL SELECT project,dataset,table_name,index_name,'analyzer_options','STRING',json_extract_string(resource,'$.analyzerOptions') FROM bq_search_index_options WHERE project={p} AND dataset={d} AND json_extract_string(resource,'$.analyzerOptions') IS NOT NULL UNION ALL SELECT project,dataset,table_name,index_name,'data_types','ARRAY<STRING>','[\"STRING\"]' FROM bq_search_index_options WHERE project={p} AND dataset={d})"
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

fn star_except_before(sql: &str) -> bool {
    let Some(star) = sql.rfind('*') else {
        return false;
    };
    let suffix = sql[star + 1..].trim();
    let Some(keyword) = suffix.get(..6) else {
        return false;
    };
    if !keyword.eq_ignore_ascii_case("EXCEPT") {
        return false;
    }
    let chars: Vec<char> = suffix[6..].trim_start().chars().collect();
    chars.first() == Some(&'(')
        && function_args(&chars, 0)
            .is_ok_and(|(_, end)| chars[end..].iter().all(|c| c.is_whitespace()))
}

struct RewriteNames<'a> {
    sql: &'a str,
    binding: Option<String>,
    encoded: Option<String>,
}
impl RewriteNames<'_> {
    fn get(&mut self, encoded: bool) -> Result<String, &'static str> {
        let (slot, stem) = if encoded {
            (&mut self.encoded, "__bq_json_value")
        } else {
            (&mut self.binding, "__bq_json_arg")
        };
        if slot.is_none() {
            let mut name = stem.to_string();
            for _ in 0..32 {
                cancellation::check()?;
                if !self
                    .sql
                    .as_bytes()
                    .windows(name.len())
                    .any(|part| part.eq_ignore_ascii_case(name.as_bytes()))
                {
                    *slot = Some(name);
                    break;
                }
                name.push('_');
            }
        }
        slot.clone().ok_or("SQL internal name limit exceeded")
    }
}
fn strip_expression_comments(sql: &str) -> Result<String, &'static str> {
    let chars: Vec<char> = sql.chars().collect();
    let mut result = String::new();
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).ok_or("unterminated quote")?;
            result.extend(&chars[i..end]);
            i = end;
        } else if let Some(end) = skip_comment(&chars, i)? {
            result.push(' ');
            i = end;
        } else {
            result.push(chars[i]);
            i += 1;
        }
    }
    Ok(result)
}

fn rewrite_functions(sql: &str, depth: usize) -> Result<String, &'static str> {
    let mut names = RewriteNames {
        sql,
        binding: None,
        encoded: None,
    };
    rewrite_functions_mode(sql, depth, true, &mut names)
}
fn rewrite_functions_nested(
    sql: &str,
    depth: usize,
    names: &mut RewriteNames<'_>,
) -> Result<String, &'static str> {
    rewrite_functions_mode(sql, depth, true, names)
}

#[inline(never)]
fn rewrite_formatted_cast(
    arg: &str,
    safe: bool,
    depth: usize,
    names: &mut RewriteNames<'_>,
) -> Result<Option<String>, &'static str> {
    let Some((cast, format)) = clause(arg, "FORMAT") else {
        return Ok(None);
    };
    let Some((value, typ)) = clause(cast, "AS") else {
        return Ok(None);
    };
    let typ = typ.trim().to_ascii_uppercase();
    if !matches!(
        typ.as_str(),
        "BYTES" | "STRING" | "DATE" | "TIME" | "DATETIME" | "TIMESTAMP"
    ) {
        return Ok(None);
    }
    let value = rewrite_functions_nested(value, depth + 1, names)?;
    let (format, zone) = clause(format, "AT TIME ZONE")
        .map_or((format, None), |(format, zone)| (format, Some(zone)));
    let format = rewrite_functions_nested(format, depth + 1, names)?;
    let zone = if let Some(zone) = zone {
        rewrite_functions_nested(zone, depth + 1, names)?
    } else {
        time_zone::sql().unwrap_or_else(|| "'UTC'".into())
    };
    let expression = if typ == "BYTES" {
        format!("bq_string_to_bytes({value}, {format})")
    } else if typ == "STRING" {
        format!("bq_internal.`format_to_string`({value}, {format}, {zone})")
    } else {
        let target = if typ == "TIMESTAMP" {
            "TIMESTAMPTZ"
        } else {
            &typ
        };
        format!("CAST(bq_parse_civil_format({value}, {format}, '{typ}', {zone}) AS {target})")
    };
    Ok(Some(if safe {
        format!("TRY({expression})")
    } else {
        expression
    }))
}

fn range_table_position(chars: &[char], end: usize) -> bool {
    let mut from = alloc::vec![false];
    let mut last = "";
    let mut i = 0;
    while i < end {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if let Some(next) = skip_comment(chars, i).ok().flatten() {
            i = next;
            continue;
        }
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(chars, i).unwrap_or(end).min(end);
            last = "other";
            continue;
        }
        if chars[i] == '(' {
            from.push(false);
            last = "other";
            i += 1;
            continue;
        }
        if chars[i] == ')' {
            if from.len() > 1 {
                from.pop();
            }
            last = "other";
            i += 1;
            continue;
        }
        if chars[i] == ',' {
            last = ",";
            i += 1;
            continue;
        }
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while i < end && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if word.eq_ignore_ascii_case("FROM") || word.eq_ignore_ascii_case("JOIN") {
                *from.last_mut().unwrap() = true;
                last = "from";
            } else {
                if [
                    "SELECT",
                    "WHERE",
                    "GROUP",
                    "HAVING",
                    "ORDER",
                    "LIMIT",
                    "QUALIFY",
                    "UNION",
                    "EXCEPT",
                    "INTERSECT",
                ]
                .iter()
                .any(|keyword| word.eq_ignore_ascii_case(keyword))
                {
                    *from.last_mut().unwrap() = false;
                }
                last = "other";
            }
            continue;
        }
        last = "other";
        i += 1;
    }
    last == "from" || last == "," && *from.last().unwrap()
}

#[inline(never)]
fn rewrite_typed_array(
    chars: &[char],
    open: usize,
    out: &mut String,
    depth: usize,
    names: &mut RewriteNames<'_>,
) -> Result<Option<usize>, &'static str> {
    let mut end_type = open + 1;
    let mut nesting = 1usize;
    while end_type < chars.len() && nesting > 0 {
        match chars[end_type] {
            '<' => nesting += 1,
            '>' => nesting -= 1,
            _ => {}
        }
        if nesting > 0 {
            end_type += 1;
        }
    }
    if nesting == 0 {
        let ty: String = chars[open + 1..end_type].iter().collect();
        let ty = ty.trim();
        let translated = if ty.to_ascii_uppercase().starts_with("NUMERIC(") && ty.ends_with(')') {
            format!("DECIMAL{}", &ty[7..])
        } else {
            structured_type(ty, 0)?
        };
        let mut literal = end_type + 1;
        while chars.get(literal).is_some_and(|c| c.is_whitespace()) {
            literal += 1;
        }
        if chars.get(literal) == Some(&'[') {
            let mut end = literal + 1;
            let mut nesting = 1usize;
            while end < chars.len() && nesting > 0 {
                if matches!(chars[end], '\'' | '"' | '`') {
                    end = skip_quoted(chars, end).ok_or("unterminated string")?;
                    continue;
                }
                match chars[end] {
                    '[' => nesting += 1,
                    ']' => nesting -= 1,
                    _ => {}
                }
                end += 1;
            }
            if nesting != 0 {
                return Err("unterminated array");
            }
            if ty.eq_ignore_ascii_case("TIMESTAMP") {
                let (items, _) = function_args(&chars[literal..end], 0)?;
                if items.is_empty() {
                    out.push_str("CAST([] AS TIMESTAMPTZ[])");
                } else {
                    let values = items
                        .iter()
                        .map(|item| {
                            rewrite_functions_nested(
                                &format!("CAST({item} AS TIMESTAMP)"),
                                depth + 1,
                                names,
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    out.push_str(&format!("[{}]", values.join(", ")));
                }
                return Ok(Some(end));
            }
            if ty.eq_ignore_ascii_case("BIGNUMERIC") {
                let (items, _) = function_args(&chars[literal..end], 0)?;
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    let item = item.trim();
                    let value = rewrite_functions_mode(item, depth + 1, false, names)?;
                    values.push(format!(
                        "bq_internal.`big_cast`({value}, false, false, false)"
                    ));
                }
                if values.is_empty() {
                    out.push_str("CAST([] AS STRUCT(__bq_bignumeric VARCHAR)[])");
                } else {
                    out.push_str(&format!("[{}]", values.join(", ")));
                }
                return Ok(Some(end));
            }
            let struct_type = ty
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("STRUCT<"))
                && ty.ends_with('>');
            let items = if struct_type {
                Some(function_args(&chars[literal..end], 0)?.0)
            } else {
                None
            };
            let null_only = items.as_ref().is_some_and(|items| {
                items
                    .iter()
                    .all(|item| item.trim().eq_ignore_ascii_case("NULL"))
            });
            let value: String = chars[literal..end].iter().collect();
            let value = if let Some(values) = items
                .as_ref()
                .map(|items| array_struct::normalize(items, depth + 1))
                .transpose()?
                .flatten()
            {
                format!("[{}]", values.join(", "))
            } else {
                rewrite_functions_mode(&value, depth + 1, false, names)?
            };
            if struct_type && !null_only {
                let fields = struct_type_fields(&ty[7..ty.len() - 1], 0)?;
                let converted = struct_cast_inline("__bq_array_item", &fields, false)?;
                out.push_str(&format!(
                    "list_transform({value}, lambda __bq_array_item: {converted})"
                ));
            } else {
                out.push_str(&format!("CAST({value} AS {translated}[])"));
            }
            return Ok(Some(end));
        }
        if out
            .trim_end()
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("AS"))
        {
            out.push_str(&format!("{translated}[]"));
            return Ok(Some(end_type + 1));
        }
    }
    Ok(None)
}

#[inline(never)]
fn rewrite_collated_aggregate(
    upper: &str,
    chars: &[char],
    open: usize,
    depth: usize,
    names: &mut RewriteNames<'_>,
) -> Result<Option<(String, usize)>, &'static str> {
    if matches!(upper, "STRING_AGG" | "ARRAY_AGG") && chars.get(open) == Some(&'(') {
        let (args, end) = function_args(chars, open)?;
        if let [arg] = args.as_slice()
            && let Some(rest) = arg.trim().get(8..)
            && arg
                .trim()
                .get(..8)
                .is_some_and(|v| v.eq_ignore_ascii_case("DISTINCT"))
            && let Some((value, spec)) = functions::unwrap_collation(rest.trim())
        {
            let value = rewrite_functions_nested(&value, depth + 1, names)?;
            let input = if upper == "STRING_AGG" {
                format!("list_filter(list({value}), lambda __value: __value IS NOT NULL)")
            } else {
                format!("list({value})")
            };
            let rows = format!(
                "list_transform({input}, lambda __value: struct_pack(v := __value, k := bq_collation_key(__value, {spec})))"
            );
            let values = format!(
                "list_transform([{rows}], lambda __rows: list_transform([list_select(__rows, list_grade_up(list_transform(__rows, lambda __item: __item.k)))], lambda __sorted: list_transform(list_filter(__sorted, lambda __item, __i: __i = 1 OR __item.k IS DISTINCT FROM __sorted[__i - 1].k), lambda __item: __item.v))[1])[1]"
            );
            let result = if upper == "STRING_AGG" {
                format!("bq_aggregate_strings({values})")
            } else {
                values
            };
            return Ok(Some((
                format!("(CASE WHEN bq_collation_key('', {spec}) IS NOT NULL THEN {result} END)"),
                end,
            )));
        }
    }
    if matches!(upper, "MIN" | "MAX") && chars.get(open) == Some(&'(') {
        let (args, end) = function_args(chars, open)?;
        if let [arg] = args.as_slice()
            && let Some((value, spec)) = functions::unwrap_collation(arg)
            && value.trim().split('.').all(|name| {
                let mut chars = name.chars();
                chars
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
        {
            let value = rewrite_functions_nested(&value, depth + 1, names)?;
            let aggregate = if upper == "MIN" { "arg_min" } else { "arg_max" };
            let mut window_end = recursive_sets::skip_trivia(chars, end)?;
            let window = if chars.get(window_end..window_end + 4).is_some_and(|word| {
                word.iter()
                    .copied()
                    .map(|c| c.to_ascii_uppercase())
                    .eq("OVER".chars())
            }) && chars
                .get(window_end + 4)
                .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
            {
                window_end = recursive_sets::skip_trivia(chars, window_end + 4)?;
                let start = window_end;
                if chars.get(window_end) == Some(&'(') {
                    window_end = crate::lexer::parenthesis_end(chars, window_end)?;
                } else if matches!(chars.get(window_end), Some('`' | '"')) {
                    window_end =
                        skip_quoted(chars, window_end).ok_or("unterminated window name")?;
                } else {
                    while chars
                        .get(window_end)
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
                    {
                        window_end += 1;
                    }
                }
                if start == window_end {
                    return Err("invalid window specification");
                }
                let body: String = chars[start..window_end].iter().collect();
                format!(
                    " OVER {}",
                    rewrite_functions_nested(&body, depth + 1, names)?
                )
            } else {
                window_end = end;
                String::new()
            };
            return Ok(Some((
                format!(
                    "(CASE WHEN bq_collation_key('', {spec}) IS NOT NULL THEN {aggregate}({value}, bq_collation_key({value}, {spec})){window} END)"
                ),
                window_end,
            )));
        }
    }
    Ok(None)
}

fn window_clause_end(chars: &[char], next: usize) -> Result<usize, &'static str> {
    let mut start = next + 4;
    while chars.get(start).is_some_and(|c| c.is_whitespace()) {
        start += 1;
    }
    if chars.get(start) == Some(&'(') {
        return Ok(function_args(chars, start)?.1);
    }
    if matches!(chars.get(start), Some('`' | '"')) {
        return skip_quoted(chars, start).ok_or("unterminated window name");
    }
    let end = lexer::word_end(chars, start);
    if end == start {
        return Err("invalid window clause");
    }
    Ok(end)
}

fn rewrite_functions_mode(
    sql: &str,
    depth: usize,
    tuples: bool,
    names: &mut RewriteNames<'_>,
) -> Result<String, &'static str> {
    cancellation::check()?;
    if depth > 64 {
        return Err("function nesting limit exceeded");
    }
    let chars: Vec<char> = sql.chars().collect();
    let named_array = sql.trim_start().strip_prefix('[').is_some_and(|items| {
        let items = items.trim_start();
        items
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("STRUCT"))
            && items[6..].trim_start().starts_with(['(', '<'])
    });
    let mut out = String::new();
    let max_output = sql
        .len()
        .saturating_mul(16)
        .saturating_add(4096)
        .min(16 * 1024 * 1024);
    let mut i = 0;
    let mut next_cancel_check = 0;
    while i < chars.len() {
        if i >= next_cancel_check {
            cancellation::check()?;
            next_cancel_check = i.saturating_add(1024);
        }
        if out.len() > max_output {
            return Err("SQL rewrite expansion limit exceeded");
        }
        let c = chars[i];
        if c == '(' {
            let prefix = out.trim_end();
            let after_select = prefix
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case("SELECT"));
            let in_array = prefix.ends_with('[')
                || prefix.ends_with(',')
                    && prefix
                        .rfind('[')
                        .is_some_and(|open| prefix.rfind(']').is_none_or(|close| open > close));
            if tuples
                && (after_select || (depth > 0 && prefix.is_empty()) || (in_array && !named_array))
            {
                let (fields, end) = function_args(&chars, i)?;
                let suffix: String = chars[end..].iter().collect();
                if fields.len() > 1
                    && !suffix.trim_start().to_ascii_uppercase().starts_with("IN ")
                    && !fields[0]
                        .trim_start()
                        .to_ascii_uppercase()
                        .starts_with("SELECT ")
                {
                    let fields = fields
                        .iter()
                        .enumerate()
                        .map(|(index, field)| {
                            Ok(format!(
                                "_field_{} := {}",
                                index + 1,
                                rewrite_functions_nested(field, depth + 1, names)?
                            ))
                        })
                        .collect::<Result<Vec<_>, &'static str>>()?;
                    out.push_str(&format!("struct_pack({})", fields.join(", ")));
                    i = end;
                    continue;
                }
            }
        }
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
            let index = rewrite_functions_nested(&index, depth + 1, names)?;
            out.push_str(&format!("bq_internal.`json_subscript`({value}, {index})"));
            i = end;
            continue;
        }
        if c == '['
            && i > 0
            && !chars[i - 1].is_whitespace()
            && let Some((start, array_literal)) = subscript_operand(&out)
            && !out[start..].eq_ignore_ascii_case("ARRAY")
            && let Some((index, end)) = subscript_content(&chars, i)
            && !index.trim().is_empty()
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
            let is_map = [
                "bq_internal.`map_from_array`(",
                "bq_internal.`map_modify`(",
                "bq_internal.`map_delete`(",
            ]
            .iter()
            .any(|prefix| operand.starts_with(prefix));
            if is_map {
                let mut key = trimmed;
                let mut safe_key = true;
                for name in ["SAFE_KEY", "KEY"] {
                    if trimmed
                        .get(..name.len())
                        .is_some_and(|s| s.eq_ignore_ascii_case(name))
                        && trimmed
                            .get(name.len()..)
                            .is_some_and(|s| s.starts_with('('))
                        && trimmed.ends_with(')')
                    {
                        key = &trimmed[name.len() + 1..trimmed.len() - 1];
                        safe_key = name == "SAFE_KEY";
                        break;
                    }
                }
                let map = operand.to_string();
                out.truncate(start);
                let key = rewrite_functions_nested(key, depth + 1, names)?;
                out.push_str(&format!(
                    "bq_internal.`map_subscript`({map}, {key}, {safe_key})"
                ));
                i = end;
                continue;
            }
            if operand.to_ascii_uppercase().starts_with("CAST(")
                && operand.to_ascii_uppercase().contains(" AS STRUCT(")
                && !operand.ends_with("[])")
            {
                if method
                    .as_deref()
                    .is_some_and(|method| method.starts_with("safe_"))
                {
                    return Err("SAFE struct subscripts are unsupported");
                }
                let index = struct_index(argument)?;
                let ordinal = if method.as_deref() == Some("ordinal") {
                    index
                } else {
                    index.checked_add(1).ok_or("struct index out of bounds")?
                };
                if ordinal == 0 {
                    return Err("struct index out of bounds");
                }
                let value = operand.to_string();
                out.truncate(start);
                out.push_str(&format!("struct_extract_at({value}, {ordinal})"));
                i = end;
                continue;
            }
            if operand.starts_with("struct_pack(") && operand.ends_with(')') {
                if method
                    .as_deref()
                    .is_some_and(|method| method.starts_with("safe_"))
                {
                    return Err("SAFE struct subscripts are unsupported");
                }
                let index = struct_index(argument)?;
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
            if method.is_none() && !out[start..].starts_with('.') {
                let array = out[start..].to_string();
                out.truncate(start);
                let index = rewrite_functions_nested(argument, depth + 1, names)?;
                out.push_str(&format!("bq_internal.`subscript`({array}, {index})"));
                i = end;
                continue;
            }
            if let Some(method) = method {
                let array = out[start..].to_string();
                out.truncate(start);
                let index = rewrite_functions_nested(argument, depth + 1, names)?;
                out.push_str(&format!("bq_internal.`array_{method}`({array}, {index})"));
                i = end;
                continue;
            }
        }
        if c == '['
            && chars[i + 1..]
                .iter()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| matches!(c, 'S' | 's' | 'N' | 'n'))
            && let Ok((items, end)) = function_args(&chars, i)
            && let Some(values) = array_struct::normalize(&items, depth + 1)?
        {
            out.push('[');
            out.push_str(&values.join(", "));
            out.push(']');
            i = end;
            continue;
        }
        if matches!(c, '\'' | '"' | '`') {
            let end = skip_quoted(&chars, i).unwrap_or(chars.len());
            out.extend(chars[i..end].iter());
            i = end;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i)? {
            out.extend(chars[i..end].iter());
            i = end;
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
            if upper == "SELECT" {
                let prefix = out.trim_end();
                let table = if let Some(before) = prefix.strip_suffix('(') {
                    let word = before
                        .trim_end()
                        .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or("");
                    ["FROM", "JOIN", "AS"]
                        .iter()
                        .any(|keyword| word.eq_ignore_ascii_case(keyword))
                } else {
                    true
                };
                if let Some((replacement, end)) = value_table::rewrite(&chars, i, table, depth)? {
                    out.push_str(&replacement);
                    i = end;
                    continue;
                }
            }
            let mut open = i;
            while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
            if matches!(upper.as_str(), "TIME" | "DATETIME")
                && matches!(chars.get(open), Some('\'' | '"'))
            {
                let end = skip_quoted(&chars, open).ok_or("unterminated temporal literal")?;
                let literal: String = chars[open..end].iter().collect();
                if literal.contains(":60") || (upper == "DATETIME" && literal.contains('t')) {
                    let function = if upper == "TIME" { "time" } else { "datetime" };
                    out.push_str(&civil_parse(&literal, function, false));
                    i = end;
                    continue;
                }
            }
            if upper == "RANGE" && chars.get(open) == Some(&'<') {
                let mut type_end = open + 1;
                while chars.get(type_end).is_some_and(|c| c.is_ascii_alphabetic()) {
                    type_end += 1;
                }
                let typ: String = chars[open + 1..type_end].iter().collect();
                if chars.get(type_end) == Some(&'>')
                    && ["DATE", "DATETIME", "TIMESTAMP"]
                        .iter()
                        .any(|t| typ.eq_ignore_ascii_case(t))
                {
                    let mut literal = type_end + 1;
                    while chars.get(literal).is_some_and(|c| c.is_whitespace()) {
                        literal += 1;
                    }
                    if matches!(chars.get(literal), Some('\'' | '"')) {
                        let end =
                            skip_quoted(&chars, literal).ok_or("unterminated range literal")?;
                        let content: String = chars[literal + 1..end - 1].iter().collect();
                        let content = content
                            .strip_prefix('[')
                            .and_then(|s| s.strip_suffix(')'))
                            .ok_or("invalid range literal")?;
                        let (start, finish) =
                            content.split_once(',').ok_or("invalid range literal")?;
                        let bound = |v: &str| {
                            let v = v.trim();
                            if v.eq_ignore_ascii_case("UNBOUNDED") || v.eq_ignore_ascii_case("NULL")
                            {
                                format!("CAST(NULL AS {typ})")
                            } else if typ.eq_ignore_ascii_case("TIMESTAMP") {
                                let zone = time_zone::sql().unwrap_or_else(|| "'UTC'".into());
                                timestamp_from_micros(&format!(
                                    "bq_parse_timestamp_zone('{}', {zone})",
                                    v.replace('\'', "''")
                                ))
                            } else {
                                format!("CAST('{}' AS {typ})", v.replace('\'', "''"))
                            }
                        };
                        let start = bound(start);
                        let finish = bound(finish);
                        out.push_str(&format!("CASE WHEN {start} IS NOT NULL AND {finish} IS NOT NULL AND {start} >= {finish} THEN error('Invalid range bounds') ELSE struct_pack(__bq_range_start := {start}, __bq_range_end := {finish}) END"));
                        i = end;
                        continue;
                    }
                }
            }
            if upper == "ARRAY"
                && chars.get(open) == Some(&'<')
                && let Some(end) = rewrite_typed_array(&chars, open, &mut out, depth, names)?
            {
                i = end;
                continue;
            }
            if upper == "STRUCT" && chars.get(open) == Some(&'<') {
                let mut end_type = open + 1;
                let mut nesting = 1usize;
                while end_type < chars.len() && nesting > 0 {
                    match chars[end_type] {
                        '<' => nesting += 1,
                        '>' => nesting -= 1,
                        _ => {}
                    }
                    end_type += 1;
                }
                if nesting != 0 {
                    return Err("unterminated struct type");
                }
                let types: String = chars[open + 1..end_type - 1].iter().collect();
                let fields = struct_type_fields(&types, 0)?;
                let mut value_open = end_type;
                while chars.get(value_open).is_some_and(|c| c.is_whitespace()) {
                    value_open += 1;
                }
                if chars.get(value_open) == Some(&'(') {
                    let (values, end) = function_args(&chars, value_open)?;
                    if fields.len() != values.len() {
                        return Err("struct field count mismatch");
                    }
                    let mut parts = Vec::new();
                    for ((name, ty), value) in fields.iter().zip(values.iter()) {
                        let value = rewrite_functions_nested(value, depth + 1, names)?;
                        parts.push(format!("{name} := CAST({value} AS {ty})"));
                    }
                    out.push_str(&format!("struct_pack({})", parts.join(", ")));
                    i = end;
                } else {
                    out.push_str(&format!(
                        "STRUCT({})",
                        fields
                            .iter()
                            .map(|(name, ty)| format!("{name} {ty}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                    i = end_type;
                }
                continue;
            }
            if matches!(
                upper.as_str(),
                "BIGNUMERIC" | "BIGDECIMAL" | "NUMERIC" | "DECIMAL"
            ) && matches!(chars.get(open), Some('\'') | Some('"'))
                && let Some(end) = skip_quoted(&chars, open)
            {
                let literal: String = chars[open..end].iter().collect();
                if matches!(upper.as_str(), "NUMERIC" | "DECIMAL") {
                    out.push_str(&format!("CAST((bq_internal.`big_cast`({literal}, false, false, true)).__bq_bignumeric AS DECIMAL(38,9))"));
                } else {
                    out.push_str(&format!(
                        "bq_internal.`big_cast`({literal}, false, false, false)"
                    ));
                }
                i = end;
                continue;
            }
            if upper == "INTERVAL" {
                let mut sign = i;
                loop {
                    while chars.get(sign).is_some_and(|c| c.is_whitespace()) {
                        sign += 1;
                    }
                    if let Some(end) = (sign < chars.len())
                        .then(|| skip_comment(&chars, sign))
                        .transpose()?
                        .flatten()
                    {
                        sign = end;
                    } else {
                        break;
                    }
                }
                if matches!(chars.get(sign), Some('\'' | '"')) {
                    let literal_end =
                        skip_quoted(&chars, sign).ok_or("unterminated interval literal")?;
                    let mut unit = literal_end;
                    while chars.get(unit).is_some_and(|c| c.is_whitespace()) {
                        unit += 1;
                    }
                    let mut unit_end = unit;
                    while chars.get(unit_end).is_some_and(|c| c.is_ascii_alphabetic()) {
                        unit_end += 1;
                    }
                    let mut to = unit_end;
                    while chars.get(to).is_some_and(|c| c.is_whitespace()) {
                        to += 1;
                    }
                    let mut to_end = to;
                    while chars.get(to_end).is_some_and(|c| c.is_ascii_alphabetic()) {
                        to_end += 1;
                    }
                    let mut finish = to_end;
                    while chars.get(finish).is_some_and(|c| c.is_whitespace()) {
                        finish += 1;
                    }
                    let mut finish_end = finish;
                    while chars
                        .get(finish_end)
                        .is_some_and(|c| c.is_ascii_alphabetic())
                    {
                        finish_end += 1;
                    }
                    let first: String = chars[unit..unit_end].iter().collect();
                    let connector: String = chars[to..to_end].iter().collect();
                    let last: String = chars[finish..finish_end].iter().collect();
                    let interval_fields = ["YEAR", "MONTH", "DAY", "HOUR", "MINUTE", "SECOND"];
                    let start = interval_fields
                        .iter()
                        .position(|field| first.eq_ignore_ascii_case(field));
                    let end = interval_fields
                        .iter()
                        .position(|field| last.eq_ignore_ascii_case(field));
                    if connector.eq_ignore_ascii_case("TO")
                        && start.zip(end).is_some_and(|(a, b)| a < b)
                    {
                        let literal: String = chars[sign..literal_end].iter().collect();
                        out.push_str(&format!("CAST(bq_parse_interval_literal({literal}, '{first}', '{last}') AS INTERVAL)"));
                        i = finish_end;
                        continue;
                    }
                }
                if !matches!(chars.get(sign), Some('\'' | '"'))
                    && let Some(unit) = interval_expression::end(&chars, sign)?
                {
                    let expression: String = chars[sign..unit].iter().collect();
                    let mut unit_end = unit;
                    while chars.get(unit_end).is_some_and(|c| c.is_ascii_alphabetic()) {
                        unit_end += 1;
                    }
                    let unit_name: String = chars[unit..unit_end].iter().collect();
                    if !interval_expression::native_constant(&expression, &unit_name) {
                        out.push_str(
                            "bq_internal.`checked_interval`(INTERVAL (bq_internal.`interval_int`(",
                        );
                        out.extend(chars[i..sign].iter());
                        out.push_str(&rewrite_functions_nested(
                            expression.trim(),
                            depth + 1,
                            names,
                        )?);
                        out.push_str(")) ");
                        out.push_str(&unit_name);
                        out.push(')');
                        i = unit_end;
                        continue;
                    }
                }
                if chars
                    .get(sign)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
                {
                    let mut end = sign + 1;
                    while chars
                        .get(end)
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
                    {
                        end += 1;
                    }
                    let mut call_open = end;
                    while chars.get(call_open).is_some_and(|c| c.is_whitespace()) {
                        call_open += 1;
                    }
                    if chars.get(call_open) == Some(&'(') {
                        end = function_args(&chars, call_open)?.1;
                    }
                    let mut unit = end;
                    while chars.get(unit).is_some_and(|c| c.is_whitespace()) {
                        unit += 1;
                    }
                    let mut unit_end = unit;
                    while chars.get(unit_end).is_some_and(|c| c.is_ascii_alphabetic()) {
                        unit_end += 1;
                    }
                    let part: String = chars[unit..unit_end].iter().collect();
                    if [
                        "YEAR",
                        "QUARTER",
                        "MONTH",
                        "WEEK",
                        "DAY",
                        "HOUR",
                        "MINUTE",
                        "SECOND",
                        "MILLISECOND",
                        "MICROSECOND",
                    ]
                    .iter()
                    .any(|p| part.eq_ignore_ascii_case(p))
                    {
                        let expression: String = chars[sign..end].iter().collect();
                        out.push_str("INTERVAL (");
                        out.push_str(&rewrite_functions_nested(&expression, depth + 1, names)?);
                        out.push(')');
                        i = end;
                        continue;
                    }
                }
                if chars.get(sign) == Some(&'-') {
                    let mut number = sign + 1;
                    while chars.get(number).is_some_and(|c| c.is_whitespace()) {
                        number += 1;
                    }
                    let mut end = number;
                    while chars.get(end).is_some_and(|c| c.is_ascii_digit()) {
                        end += 1;
                    }
                    if end > number && chars.get(end).is_none_or(|c| c.is_whitespace()) {
                        out.push_str(&name);
                        out.extend(chars[i..sign].iter());
                        out.push_str("'-");
                        out.extend(chars[number..end].iter());
                        out.push('\'');
                        i = end;
                        continue;
                    }
                }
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
                        rewrite_functions_nested(&args[0], depth + 1, names)?
                    } else {
                        format!(
                            "[{}]",
                            args.iter()
                                .map(|a| rewrite_functions_nested(a, depth + 1, names))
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
                    let comparison = if negated { "NOT " } else { "" };
                    let all = quantifier.eq_ignore_ascii_case("ALL");
                    let decisive = if all { "FALSE" } else { "TRUE" };
                    let fallback = if all { "TRUE" } else { "FALSE" };
                    out.push_str(&format!("(SELECT CASE WHEN count(*)=0 THEN {fallback} WHEN count_if(m IS {decisive})>0 THEN {decisive} WHEN count_if(m IS NULL)>0 THEN NULL ELSE {fallback} END FROM (SELECT {comparison}bq_like({value}, pattern) AS m FROM UNNEST({patterns}) AS bq_patterns(pattern)))"));
                    i = end;
                    continue;
                }
            }
            if upper == "GROUPING" && chars.get(open) == Some(&'(') {
                let (args, end) = function_args(&chars, open)?;
                if args.is_empty() {
                    return Err("GROUPING requires arguments");
                }
                let args = args
                    .iter()
                    .map(|arg| rewrite_functions_nested(arg, depth + 1, names))
                    .collect::<Result<Vec<_>, _>>()?;
                out.push_str(&format!("CAST(GROUPING({}) AS BIGINT)", args.join(", ")));
                i = end;
                continue;
            }
            if let Some((replacement, end)) =
                rewrite_collated_aggregate(&upper, &chars, open, depth, names)?
            {
                out.push_str(&replacement);
                i = end;
                continue;
            }
            if upper == "COUNT" && chars.get(open) == Some(&'(') {
                let (args, end) = function_args(&chars, open)?;
                if let [arg] = args.as_slice()
                    && let Some(rest) = arg.trim().get(8..)
                    && arg
                        .trim()
                        .get(..8)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("DISTINCT"))
                    && let Some((value, spec)) = functions::unwrap_collation(rest.trim())
                {
                    let value = rewrite_functions_nested(&value, depth + 1, names)?;
                    out.push_str(&format!(
                        "COUNT(DISTINCT bq_collation_key({value}, {spec}))"
                    ));
                    i = end;
                    continue;
                }
                if let [arg] = args.as_slice()
                    && let Some((value, key, extremum)) = clause(arg, "HAVING MIN")
                        .map(|(v, k)| (v, k, "min"))
                        .or_else(|| clause(arg, "HAVING MAX").map(|(v, k)| (v, k, "max")))
                {
                    let tail = recursive_sets::skip_trivia(&chars, end)?;
                    if chars.get(tail..tail + 4).is_some_and(|word| {
                        word.iter()
                            .zip("OVER".chars())
                            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
                    }) && chars
                        .get(tail + 4)
                        .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != '_')
                    {
                        return Err("HAVING modifier is not allowed with OVER");
                    }
                    let (value, key) = (value.trim(), key.trim());
                    let distinct = starts_distinct(value);
                    let value = if distinct {
                        value[8..].trim_start()
                    } else {
                        value
                    };
                    let simple = |text: &str| {
                        text.split('.').all(|part| {
                            let mut chars = part.chars();
                            chars
                                .next()
                                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
                        })
                    };
                    if !simple(key) || !(value == "*" && !distinct || simple(value)) {
                        return Err("unsupported COUNT HAVING expression");
                    }
                    let included = if distinct {
                        format!(
                            "CASE WHEN {value} IS NULL THEN NULL ELSE create_sort_key({value}, 'ASC NULLS LAST', CAST('' AS VARCHAR), 'ASC NULLS LAST') END"
                        )
                    } else if value == "*" {
                        "1".to_string()
                    } else {
                        format!("CAST({value} IS NOT NULL AS BIGINT)")
                    };
                    let function = if distinct {
                        "count_distinct_having"
                    } else {
                        "count_having"
                    };
                    out.push_str(&format!("bq_{function}_{extremum}(CASE WHEN {key} IS NULL THEN NULL ELSE create_sort_key(bq_internal.`orderable`({key}, {key}), 'ASC NULLS LAST', CAST('' AS VARCHAR), 'ASC NULLS LAST') END, {included}, CAST(CASE WHEN typeof({key}) IN ('FLOAT', 'DOUBLE') THEN coalesce(isnan(TRY_CAST({key} AS DOUBLE)), FALSE) ELSE FALSE END AS BIGINT))"));
                    i = end;
                    continue;
                }
            }
            if chars.get(open) == Some(&'(')
                && matches!(
                    upper.as_str(),
                    "SQRT"
                        | "LN"
                        | "LOG"
                        | "LOG10"
                        | "ACOS"
                        | "ASIN"
                        | "ACOSH"
                        | "ATANH"
                        | "EXP"
                        | "POW"
                        | "POWER"
                        | "SINH"
                        | "COSH"
                        | "SIN"
                        | "COS"
                        | "TAN"
                        | "RADIANS"
                        | "DEGREES"
                )
            {
                let (args, end) = function_args(&chars, open)?;
                let args = args
                    .iter()
                    .map(|arg| {
                        if matches!(upper.as_str(), "RADIANS" | "DEGREES")
                            && arg.trim().eq_ignore_ascii_case("NULL")
                        {
                            Ok("CAST(NULL AS DOUBLE)".to_string())
                        } else {
                            rewrite_functions_nested(arg, depth + 1, names)
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let safe = out
                    .get(out.len().saturating_sub(5)..)
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case("SAFE."))
                    && out
                        .get(..out.len() - 5)
                        .and_then(|prefix| prefix.chars().next_back())
                        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
                if safe {
                    out.truncate(out.len() - 5);
                }
                let call = if safe && matches!(upper.as_str(), "SQRT" | "LN") && args.len() == 1 {
                    format!(
                        "list_transform([{}], lambda _bq_value: bq_internal.`math_{}`(_bq_value, true))[1]",
                        args[0],
                        upper.to_ascii_lowercase()
                    )
                } else {
                    format!(
                        "bq_internal.`math_{}`({}, {safe})",
                        upper.to_ascii_lowercase(),
                        args.join(", ")
                    )
                };
                out.push_str(&call);
                i = end;
                continue;
            }
            if upper == "ERROR" && chars.get(open) == Some(&'(') {
                let (args, end) = function_args(&chars, open)?;
                if let [arg] = args.as_slice() {
                    let safe = out
                        .get(out.len().saturating_sub(5)..)
                        .is_some_and(|s| s.eq_ignore_ascii_case("SAFE."))
                        && out
                            .get(..out.len() - 5)
                            .and_then(|s| s.chars().next_back())
                            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
                    if safe {
                        out.truncate(out.len() - 5);
                    }
                    let arg = if arg.trim().eq_ignore_ascii_case("NULL") {
                        "CAST(NULL AS VARCHAR)".to_string()
                    } else {
                        rewrite_functions_nested(arg, depth + 1, names)?
                    };
                    if safe {
                        out.push_str(&format!("list_extract(list_transform([{arg}], lambda __bq_safe_error: CASE WHEN typeof(__bq_safe_error) = 'VARCHAR' THEN NULL ELSE error('ERROR requires STRING') END), 1)"));
                    } else {
                        out.push_str(&format!("error('__bq_user_error_v1__' || to_base64(encode(coalesce({arg}, 'Input to ERROR function must not be NULL'))))"));
                    }
                    i = end;
                    continue;
                }
            }
            if upper == "TIMESTAMP"
                && sql
                    .trim_start()
                    .to_ascii_uppercase()
                    .starts_with("CREATE TABLE ")
                && chars.get(open) == Some(&'(')
            {
                let (args, end) = function_args(&chars, open)?;
                if args.len() == 1 && args[0].trim() == "12" {
                    out.push_str("STRUCT(__bq_timestamp_picos HUGEINT)");
                    i = end;
                    continue;
                }
            }
            if matches!(upper.as_str(), "CAST" | "SAFE_CAST")
                && chars.get(open) == Some(&'(')
                && let Some(end) = rewrite_cast(&upper, &chars, open, &mut out, depth, names)?
            {
                i = end;
                continue;
            }
            if upper == "UNNEST" && chars.get(open) == Some(&'(') {
                let (args, end) = function_args(&chars, open)?;
                let raw_arg: String = chars[open + 1..end - 1].iter().collect();
                let typed_struct = raw_arg
                    .trim_start()
                    .to_ascii_uppercase()
                    .starts_with("ARRAY<STRUCT<");
                let first = offset_word(&chars, end, true);
                let unaliased = first.as_ref().is_none_or(|(name, _)| {
                    [
                        "WITH", "WHERE", "GROUP", "ORDER", "LIMIT", "JOIN", "LEFT", "RIGHT",
                        "FULL", "CROSS", "ON", "QUALIFY", "UNION", "HAVING",
                    ]
                    .iter()
                    .any(|word| name.eq_ignore_ascii_case(word))
                });
                let struct_literal = raw_arg.trim_start().strip_prefix('[').is_some_and(|items| {
                    let items = items.trim_start();
                    items
                        .get(..6)
                        .is_some_and(|word| word.eq_ignore_ascii_case("STRUCT"))
                        && items[6..].trim_start().starts_with('(')
                });
                let expand_aliased = if !unaliased && (typed_struct || struct_literal) {
                    let raw_chars: Vec<char> = raw_arg.trim().chars().collect();
                    let open = if typed_struct {
                        raw_chars.iter().position(|c| *c == '[')
                    } else {
                        Some(0)
                    };
                    let direct = open
                        .and_then(|open| subscript_content(&raw_chars, open))
                        .is_some_and(|(_, end)| end == raw_chars.len());
                    let columns = first.as_ref().is_some_and(|(_, end)| {
                        recursive_sets::skip_trivia(&chars, *end)
                            .ok()
                            .and_then(|next| chars.get(next))
                            .is_some_and(|c| *c == '(')
                    });
                    direct && !columns
                } else {
                    false
                };
                let arg = if (args.len() == 1 || typed_struct) && (unaliased || expand_aliased) {
                    Some(rewrite_functions_nested(&raw_arg, depth + 1, names)?)
                } else {
                    None
                };
                let before = out.trim_end();
                let word = before
                    .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or("");
                let table_unnest = before.ends_with(',')
                    || word.eq_ignore_ascii_case("FROM")
                    || word.eq_ignore_ascii_case("JOIN");
                if table_unnest && unaliased && !typed_struct && args.len() > 1 {
                    let values = args
                        .iter()
                        .map(|arg| rewrite_functions_nested(arg, depth + 1, names))
                        .collect::<Result<Vec<_>, _>>()?;
                    let zipped = array_zip::render_unnest(&values)?;
                    if let Some((with, after_with)) = offset_word(&chars, end, false)
                        && with.eq_ignore_ascii_case("WITH")
                        && let Some((offset, after_offset)) = offset_word(&chars, after_with, false)
                        && offset.eq_ignore_ascii_case("OFFSET")
                    {
                        let (name, close) = match offset_word(&chars, after_offset, true) {
                            Some((name, _))
                                if [
                                    "WHERE", "GROUP", "ORDER", "LIMIT", "JOIN", "INNER", "LEFT",
                                    "RIGHT", "FULL", "CROSS", "ON", "USING", "QUALIFY", "UNION",
                                ]
                                .iter()
                                .any(|word| name.eq_ignore_ascii_case(word)) =>
                            {
                                ("offset".to_string(), after_offset)
                            }
                            Some(value) => value,
                            None => ("offset".to_string(), after_offset),
                        };
                        let name = if name.starts_with('`') {
                            name
                        } else {
                            format!("`{name}`")
                        };
                        out.push_str(&format!("(SELECT unnest(_bq_item), _bq_ordinal - 1 AS {name} FROM UNNEST({zipped}) WITH ORDINALITY AS _bq_multi_items(_bq_item, _bq_ordinal)) "));
                        i = close;
                    } else {
                        out.push_str(&format!("(SELECT unnest(_bq_item) FROM UNNEST({zipped}) AS _bq_multi_items(_bq_item))"));
                        i = end;
                    }
                    continue;
                }
                let struct_array = table_unnest
                    && (unaliased || expand_aliased)
                    && (typed_struct
                        || arg.as_ref().is_some_and(|arg| {
                            let arg = arg.trim_start();
                            arg.strip_prefix('[')
                                .is_some_and(|items| items.trim_start().starts_with("struct_pack("))
                                || (arg.starts_with("CAST([") && arg.contains(" AS STRUCT("))
                        }));
                let (alias, next) = match first {
                    Some((ref name, _)) if name.eq_ignore_ascii_case("WITH") => {
                        ("_bq_item".to_string(), end)
                    }
                    Some((name, next)) => (name, next),
                    None => (String::new(), end),
                };
                if let Some((with, next)) = offset_word(&chars, next, false)
                    && with.eq_ignore_ascii_case("WITH")
                    && let Some((offset, next)) = offset_word(&chars, next, false)
                    && offset.eq_ignore_ascii_case("OFFSET")
                {
                    let (offset, end) = match offset_word(&chars, next, true) {
                        Some((name, _))
                            if [
                                "WHERE", "GROUP", "ORDER", "LIMIT", "JOIN", "INNER", "LEFT",
                                "RIGHT", "FULL", "CROSS", "ON", "USING", "QUALIFY", "UNION",
                            ]
                            .iter()
                            .any(|word| name.eq_ignore_ascii_case(word)) =>
                        {
                            ("offset".to_string(), next)
                        }
                        Some(value) => value,
                        None => ("offset".to_string(), next),
                    };
                    if (args.len() != 1 && !typed_struct) || alias.is_empty() {
                        return Err("invalid UNNEST arguments");
                    }
                    let arg = rewrite_functions_nested(&raw_arg, depth + 1, names)?;
                    let quote = |name: &str| {
                        if name.starts_with('`') {
                            name.to_string()
                        } else {
                            format!("`{name}`")
                        }
                    };
                    let expand_fields = struct_array
                        && (unaliased
                            || (!alias.starts_with('`')
                                && !alias.eq_ignore_ascii_case(&offset)
                                && sql
                                    .to_ascii_lowercase()
                                    .match_indices(&alias.to_ascii_lowercase())
                                    .count()
                                    == 1));
                    if expand_fields {
                        out.push_str(&format!("(SELECT unnest(_bq_item), _bq_ordinal - 1 AS {} FROM UNNEST({arg}) WITH ORDINALITY AS _bq_offset_items(_bq_item, _bq_ordinal)) ", quote(&offset)));
                    } else {
                        out.push_str(&format!("(SELECT _bq_item AS {}, _bq_ordinal - 1 AS {} FROM UNNEST({arg}) WITH ORDINALITY AS _bq_offset_items(_bq_item, _bq_ordinal)) ", quote(&alias), quote(&offset)));
                    }
                    i = end;
                    continue;
                }
                if struct_array {
                    let arg = arg.unwrap();
                    out.push_str(&format!(
                        "(SELECT unnest(_bq_item) FROM UNNEST({arg}) AS _bq_struct_items(_bq_item))"
                    ));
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
                let arg = rewrite_functions_mode(&args[0], depth + 1, false, names)?;
                out.push_str(&format!("(SELECT UNNEST({arg}))"));
                i = end;
                continue;
            }
            let dispatch_name = if out.trim_end().ends_with('.') && net_signature(&upper).is_some()
            {
                "$NET_FUNCTION"
            } else {
                upper.as_str()
            };
            if chars.get(open) == Some(&'(')
                && !(upper == "REPLACE"
                    && (out.trim_end().ends_with('*') || star_except_before(&out)))
                && !(upper == "RANGE" && range_table_position(&chars, start))
                && matches!(
                    dispatch_name,
                    "$NET_FUNCTION"
                        | "CURRENT_DATE"
                        | "CURRENT_TIME"
                        | "CURRENT_DATETIME"
                        | "CURRENT_TIMESTAMP"
                        | "DATE"
                        | "TIME"
                        | "DATETIME"
                        | "TIMESTAMP"
                        | "ABS"
                        | "SIGN"
                        | "ROUND"
                        | "TRUNC"
                        | "FLOOR"
                        | "CEIL"
                        | "CEILING"
                        | "SUM"
                        | "COUNTIF"
                        | "AVG"
                        | "MIN"
                        | "MAX"
                        | "SAFE_DIVIDE"
                        | "ST_ASGEOJSON"
                        | "REGEXP_INSTR"
                        | "INSTR"
                        | "SOUNDEX"
                        | "INITCAP"
                        | "EDIT_DISTANCE"
                        | "REPLACE"
                        | "TRIM"
                        | "LTRIM"
                        | "RTRIM"
                        | "STARTS_WITH"
                        | "ENDS_WITH"
                        | "STRPOS"
                        | "LEFT"
                        | "RIGHT"
                        | "NORMALIZE"
                        | "NORMALIZE_AND_CASEFOLD"
                        | "CORR"
                        | "COVAR_POP"
                        | "COVAR_SAMP"
                        | "VAR_POP"
                        | "VAR_SAMP"
                        | "VARIANCE"
                        | "STDDEV"
                        | "STDDEV_POP"
                        | "STDDEV_SAMP"
                        | "TO_CODE_POINTS"
                        | "EUCLIDEAN_DISTANCE"
                        | "COSINE_DISTANCE"
                        | "DOT_PRODUCT"
                        | "MANHATTAN_DISTANCE"
                        | "CODE_POINTS_TO_STRING"
                        | "CODE_POINTS_TO_BYTES"
                        | "CHR"
                        | "TO_BASE32"
                        | "FROM_BASE32"
                        | "SAFE_CONVERT_BYTES_TO_STRING"
                        | "REGEXP_CONTAINS"
                        | "REGEXP_MATCH"
                        | "REGEXP_EXTRACT"
                        | "REGEXP_EXTRACT_ALL"
                        | "REGEXP_SUBSTR"
                        | "LOGICAL_AND"
                        | "LOGICAL_OR"
                        | "FORMAT"
                        | "JSON_CONTAINS"
                        | "SPLIT"
                        | "REPEAT"
                        | "LPAD"
                        | "RPAD"
                        | "CONCAT"
                        | "ARRAY_TO_STRING"
                        | "ELEMENTWISE_SUM"
                        | "ELEMENTWISE_AVG"
                        | "ARRAY_ZIP"
                        | "ADD_MONTHS"
                        | "NEXT_DAY"
                        | "MONTHS_BETWEEN"
                        | "BIT_CAST_TO_BYTES"
                        | "BIT_CAST_TO_INT32"
                        | "BIT_CAST_TO_UINT32"
                        | "BIT_CAST_TO_INT64"
                        | "BIT_CAST_TO_UINT64"
                        | "BIT_CAST_TO_FLOAT"
                        | "BIT_CAST_TO_DOUBLE"
                        | "ENCODE_VECTOR"
                        | "DECODE_VECTOR"
                        | "VECTOR_DIMENSION_COUNT"
                        | "VECTOR_ENCODING"
                        | "L1_NORM"
                        | "L2_NORM"
                        | "MAP_FROM_ARRAY"
                        | "MAP_GET"
                        | "MAP_CONTAINS_KEY"
                        | "MAP_CARDINALITY"
                        | "MAP_EMPTY"
                        | "MAP_ENTRIES_SORTED"
                        | "MAP_ENTRIES_UNSORTED"
                        | "MAP_KEYS_SORTED"
                        | "MAP_KEYS_UNSORTED"
                        | "MAP_VALUES_SORTED"
                        | "MAP_VALUES_UNSORTED"
                        | "MAP_VALUES_SORTED_BY_KEY"
                        | "MAP_INSERT"
                        | "MAP_INSERT_OR_REPLACE"
                        | "MAP_REPLACE"
                        | "MAP_DELETE"
                        | "MAP_FILTER"
                        | "JUSTIFY_HOURS"
                        | "JUSTIFY_DAYS"
                        | "JUSTIFY_INTERVAL"
                        | "MAKE_INTERVAL"
                        | "RANGE_INTERSECT"
                        | "IFERROR"
                        | "WITH"
                        | "ISERROR"
                        | "NULLIFERROR"
                        | "NULLIF"
                        | "ARRAY_INCLUDES"
                        | "ARRAY_INCLUDES_ANY"
                        | "ARRAY_INCLUDES_ALL"
                        | "ARRAY_FILTER"
                        | "ARRAY_TRANSFORM"
                        | "APPLY"
                        | "ARRAY_REDUCE"
                        | "ARRAY_IS_DISTINCT"
                        | "ARRAY_DISTINCT"
                        | "ARRAY_FIND"
                        | "ARRAY_FIND_ALL"
                        | "ARRAY_OFFSET"
                        | "ARRAY_OFFSETS"
                        | "ARRAY_FIRST_N"
                        | "ARRAY_FIRST"
                        | "ARRAY_LAST"
                        | "ARRAY_CONCAT"
                        | "GREATEST"
                        | "LEAST"
                        | "STRUCT"
                        | "DATE_DIFF"
                        | "DATETIME_DIFF"
                        | "TIME_DIFF"
                        | "TO_HEX"
                        | "LOWER"
                        | "UPPER"
                        | "LCASE"
                        | "UCASE"
                        | "FORMAT_DATE"
                        | "FORMAT_TIME"
                        | "FORMAT_DATETIME"
                        | "PARSE_TIME"
                        | "PARSE_DATETIME"
                        | "UNIX_SECONDS"
                        | "APPROX_TOP_SUM"
                        | "APPROX_TOP_COUNT"
                        | "APPROX_QUANTILES"
                        | "JSON_ARRAY"
                        | "JSON_OBJECT"
                        | "JSON_ARRAY_APPEND"
                        | "JSON_ARRAY_INSERT"
                        | "JSON_SET"
                        | "JSON_REMOVE"
                        | "JSON_KEYS"
                        | "CONTAINS_SUBSTR"
                        | "TEXT_ANALYZE"
                        | "SEARCH"
                        | "JSON_STRIP_NULLS"
                        | "JSON_VALUE_ARRAY"
                        | "JSON_EXTRACT_ARRAY"
                        | "JSON_EXTRACT_STRING_ARRAY"
                        | "LAX_BOOL"
                        | "LAX_STRING"
                        | "LAX_INT32"
                        | "LAX_UINT32"
                        | "LAX_UINT64"
                        | "LAX_FLOAT"
                        | "LAX_DOUBLE"
                        | "LAX_BOOL_ARRAY"
                        | "LAX_STRING_ARRAY"
                        | "INT64_ARRAY"
                        | "INT32_ARRAY"
                        | "UINT32_ARRAY"
                        | "UINT64_ARRAY"
                        | "BOOL_ARRAY"
                        | "STRING_ARRAY"
                        | "DOUBLE_ARRAY"
                        | "FLOAT64_ARRAY"
                        | "FLOAT_ARRAY"
                        | "LAX_INT32_ARRAY"
                        | "LAX_INT64_ARRAY"
                        | "LAX_UINT32_ARRAY"
                        | "LAX_UINT64_ARRAY"
                        | "LAX_FLOAT_ARRAY"
                        | "LAX_DOUBLE_ARRAY"
                        | "PARSE_JSON"
                        | "INT64"
                        | "INT32"
                        | "FLOAT"
                        | "UINT32"
                        | "UINT64"
                        | "BOOL"
                        | "STRING"
                        | "JSON_VALUE"
                        | "JSON_QUERY"
                        | "JSON_EXTRACT"
                        | "LAX_INT64"
                        | "JSON_QUERY_ARRAY"
                        | "JSON_TYPE"
                        | "JSON_FLATTEN"
                        | "EXTRACT"
                        | "EXTRACT_INT64"
                        | "EXTRACT_UINT64"
                        | "EXTRACT_FLOAT64"
                        | "EXTRACT_POINT_INT64"
                        | "EXTRACT_POINT_UINT64"
                        | "EXTRACT_POINT_FLOAT64"
                        | "EXTRACT_RELATIVE_RANK_INT64"
                        | "EXTRACT_RELATIVE_RANK_UINT64"
                        | "EXTRACT_RELATIVE_RANK_FLOAT64"
                        | "EXTRACT_RELATIVE_RANK_DOUBLE"
                        | "MERGE_RELATIVE_RANK_INT64"
                        | "MERGE_RELATIVE_RANK_UINT64"
                        | "MERGE_RELATIVE_RANK_FLOAT64"
                        | "MERGE_RELATIVE_RANK_DOUBLE"
                        | "INIT_DOUBLE"
                        | "EXTRACT_DOUBLE"
                        | "EXTRACT_POINT_DOUBLE"
                        | "MERGE_DOUBLE"
                        | "MERGE_POINT_DOUBLE"
                        | "INIT"
                        | "MERGE"
                        | "MERGE_PARTIAL"
                        | "INIT_INT64"
                        | "INIT_UINT64"
                        | "INIT_FLOAT64"
                        | "MERGE_INT64"
                        | "MERGE_UINT64"
                        | "MERGE_FLOAT64"
                        | "MERGE_POINT_INT64"
                        | "MERGE_POINT_UINT64"
                        | "MERGE_POINT_FLOAT64"
                        | "ANY_VALUE"
                        | "LAG"
                        | "LEAD"
                        | "NTH_VALUE"
                        | "NTILE"
                        | "PERCENTILE_CONT"
                        | "PERCENTILE_DISC"
                        | "ARRAY_AGG"
                        | "ARRAY_CONCAT_AGG"
                        | "STRING_AGG"
                        | "BYTE_LENGTH"
                        | "OCTET_LENGTH"
                        | "LENGTH"
                        | "CHAR_LENGTH"
                        | "CHARACTER_LENGTH"
                        | "ASCII"
                        | "FROM_PROTO"
                        | "STRING_TO_BYTES"
                        | "SPLIT_SUBSTR"
                        | "SEC"
                        | "CSC"
                        | "SECH"
                        | "CSCH"
                        | "COTH"
                        | "COT"
                        | "UNICODE"
                        | "REVERSE"
                        | "TRANSLATE"
                        | "BIT_LENGTH"
                        | "TYPEOF"
                        | "RANGE"
                        | "BIT_COUNT"
                        | "BIT_AND"
                        | "BIT_OR"
                        | "BIT_XOR"
                        | "DATE_ADD"
                        | "DATE_SUB"
                        | "DATE_TRUNC"
                        | "DATETIME_ADD"
                        | "DATETIME_SUB"
                        | "DATETIME_TRUNC"
                        | "TIME_ADD"
                        | "TIME_SUB"
                        | "TIME_TRUNC"
                        | "TIMESTAMP_ADD"
                        | "TIMESTAMP_SUB"
                        | "TIMESTAMP_TRUNC"
                        | "GENERATE_DATE_ARRAY"
                        | "GENERATE_TIMESTAMP_ARRAY"
                        | "PARSE_DATE"
                        | "PARSE_TIMESTAMP"
                        | "LAST_DAY"
                        | "SUBSTR"
                        | "SUBSTRING"
                        | "UNIX_DATE"
                        | "DATE_FROM_UNIX_DATE"
                        | "RANGE_START"
                        | "RANGE_END"
                        | "DATE_BUCKET"
                        | "DATETIME_BUCKET"
                        | "TIMESTAMP_BUCKET"
                        | "TIMESTAMP_DIFF"
                        | "TIMESTAMP_SECONDS"
                        | "TIMESTAMP_MILLIS"
                        | "TIMESTAMP_MICROS"
                        | "UNIX_MILLIS"
                        | "UNIX_MICROS"
                        | "FORMAT_TIMESTAMP"
                        | "SAFE_ADD"
                        | "SAFE_MULTIPLY"
                        | "SAFE_NEGATE"
                        | "PARSE_BIGNUMERIC"
                        | "PARSE_NUMERIC"
                        | "SAFE_SUBTRACT"
                        | "DIV"
                        | "MOD"
                        | "JSON_EXTRACT_SCALAR"
                        | "TO_JSON_STRING"
                        | "TO_JSON"
                        | "LAX_FLOAT64"
                        | "FLOAT64"
                        | "DOUBLE"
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
                let safe_stat_operand = matches!(
                    upper.as_str(),
                    "VAR_POP" | "VAR_SAMP" | "VARIANCE" | "STDDEV" | "STDDEV_POP" | "STDDEV_SAMP"
                ) && args.len() == 1
                    && stat_aggregation::safe_operand(&args[0]);
                let args_original = args;
                let mut args: Vec<String> = args_original
                    .iter()
                    .enumerate()
                    .map(|(index, s)| {
                        if let Some((parameters, body)) = s.split_once("->") {
                            let zip_parameters = parameters
                                .split_once("=>")
                                .map_or(parameters, |(_, value)| value)
                                .trim();
                            let zip_lambda = upper == "ARRAY_ZIP"
                                && zip_parameters.starts_with('(')
                                && zip_parameters.ends_with(')');
                            if (upper == "ARRAY_REDUCE" && (1..=3).contains(&index))
                                || zip_lambda
                                || (upper == "APPLY" && index == 0 && args_original.len() == 1)
                                || (matches!(
                                    upper.as_str(),
                                    "ARRAY_FILTER" | "ARRAY_TRANSFORM" | "MAP_FILTER" | "APPLY"
                                ) && index == 1)
                                || upper == "MAP_REPLACE"
                            {
                                return Ok(format!(
                                    "{parameters}->{}",
                                    rewrite_functions_nested(body, depth + 1, names)?
                                ));
                            }
                        }
                        rewrite_functions_nested(s, depth + 1, names)
                    })
                    .collect::<Result<_, _>>()?;
                if matches!(
                    upper.as_str(),
                    "DATE_BUCKET" | "DATETIME_BUCKET" | "TIMESTAMP_BUCKET"
                ) {
                    for index in [0, 2] {
                        if let (Some(original), Some(value)) =
                            (args_original.get(index), args.get_mut(index))
                            && temporal_literal(original, "DATE") == original.trim()
                            && temporal_literal(value, "DATE") != value.trim()
                            && !value.trim().eq_ignore_ascii_case("NULL")
                        {
                            *value = format!("CAST({value} AS VARCHAR)");
                        }
                    }
                }
                if upper == "APPLY" && args.len() == 1 && out.trim_end().ends_with('.') {
                    let dot = out.trim_end().len() - 1;
                    let before = out[..dot].trim_end();
                    let start =
                        chained_apply_receiver(before).ok_or("invalid chained APPLY input")?;
                    let receiver = before[start..].to_string();
                    out.truncate(start);
                    args.insert(0, receiver);
                }
                let mut safe = out
                    .get(out.len().saturating_sub(5)..)
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case("SAFE."))
                    && out
                        .get(..out.len() - 5)
                        .and_then(|prefix| prefix.chars().next_back())
                        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
                if safe {
                    out.truncate(out.len() - 5);
                }
                if rewrite_net_call(&upper, &args, &mut out, safe)? {
                    continue;
                }
                let hll = matches!(
                    upper.as_str(),
                    "EXTRACT" | "INIT" | "MERGE" | "MERGE_PARTIAL"
                ) && take_function_namespace(&mut out, "HLL_COUNT");
                if hll
                    && out
                        .get(out.len().saturating_sub(5)..)
                        .is_some_and(|v| v.eq_ignore_ascii_case("SAFE."))
                {
                    let prefix = &out[..out.len() - 5];
                    if prefix
                        .chars()
                        .next_back()
                        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
                    {
                        out.truncate(out.len() - 5);
                        safe = true;
                    }
                }
                let kll =
                    !hll && matches!(
                        upper.as_str(),
                        "EXTRACT_INT64"
                            | "EXTRACT_UINT64"
                            | "EXTRACT_FLOAT64"
                            | "EXTRACT_POINT_INT64"
                            | "EXTRACT_POINT_UINT64"
                            | "EXTRACT_POINT_FLOAT64"
                            | "EXTRACT_RELATIVE_RANK_INT64"
                            | "EXTRACT_RELATIVE_RANK_UINT64"
                            | "EXTRACT_RELATIVE_RANK_FLOAT64"
                            | "EXTRACT_RELATIVE_RANK_DOUBLE"
                            | "MERGE_RELATIVE_RANK_INT64"
                            | "MERGE_RELATIVE_RANK_UINT64"
                            | "MERGE_RELATIVE_RANK_FLOAT64"
                            | "MERGE_RELATIVE_RANK_DOUBLE"
                            | "INIT_DOUBLE"
                            | "EXTRACT_DOUBLE"
                            | "EXTRACT_POINT_DOUBLE"
                            | "MERGE_DOUBLE"
                            | "MERGE_POINT_DOUBLE"
                            | "INIT_INT64"
                            | "INIT_UINT64"
                            | "INIT_FLOAT64"
                            | "MERGE_INT64"
                            | "MERGE_UINT64"
                            | "MERGE_FLOAT64"
                            | "MERGE_POINT_INT64"
                            | "MERGE_POINT_UINT64"
                            | "MERGE_POINT_FLOAT64"
                            | "MERGE_PARTIAL"
                    ) && take_function_namespace(&mut out, "KLL_QUANTILES");
                let (value, new_safe) = rewrite_function_dispatch(FunctionDispatch {
                    upper: &upper,
                    args: &args,
                    hll,
                    kll,
                    safe,
                    sql,
                    chars: &chars,
                    out: &out,
                    next,
                    end,
                    window,
                    safe_stat_operand,
                    depth,
                    names,
                    i: &mut i,
                })?;
                safe = new_safe;
                if safe
                    && !matches!(
                        upper.as_str(),
                        "JSON_OBJECT"
                            | "CONCAT"
                            | "ARRAY_ZIP"
                            | "ENCODE_VECTOR"
                            | "EUCLIDEAN_DISTANCE"
                            | "COSINE_DISTANCE"
                            | "DOT_PRODUCT"
                            | "MANHATTAN_DISTANCE"
                            | "DIV"
                            | "ARRAY_FIRST_N"
                            | "ARRAY_FIRST"
                            | "ARRAY_LAST"
                            | "RANGE_INTERSECT"
                            | "REGEXP_EXTRACT"
                            | "REGEXP_SUBSTR"
                            | "SUBSTR"
                            | "SUBSTRING"
                            | "PARSE_TIMESTAMP"
                            | "PARSE_DATE"
                            | "PARSE_TIME"
                            | "PARSE_DATETIME"
                            | "PARSE_NUMERIC"
                            | "PARSE_BIGNUMERIC"
                            | "PARSE_JSON"
                            | "INT64"
                            | "INT32"
                            | "UINT32"
                            | "UINT64"
                            | "FLOAT"
                            | "INT32_ARRAY"
                            | "UINT32_ARRAY"
                            | "UINT64_ARRAY"
                            | "FLOAT_ARRAY"
                            | "FLOAT64"
                            | "DOUBLE"
                            | "INT64_ARRAY"
                            | "BOOL_ARRAY"
                            | "STRING_ARRAY"
                            | "DOUBLE_ARRAY"
                            | "FLOAT64_ARRAY"
                            | "BOOL"
                            | "STRING"
                    )
                {
                    out.push_str(&format!("TRY({value})"));
                } else {
                    out.push_str(&value);
                }
                continue;
            }
            if chars.get(open) == Some(&'(')
                && out
                    .get(out.len().saturating_sub(5)..)
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case("SAFE."))
                && out
                    .get(..out.len() - 5)
                    .and_then(|prefix| prefix.chars().next_back())
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
            {
                let (args, end) = function_args(&chars, open)?;
                let args = args
                    .iter()
                    .map(|arg| rewrite_functions_nested(arg, depth + 1, names))
                    .collect::<Result<Vec<_>, _>>()?;
                out.truncate(out.len() - 5);
                out.push_str(&format!("TRY({name}({}))", args.join(", ")));
                i = end;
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
    if depth > 0
        && let Some(rewritten) = arithmetic::aggregate_expression(&out)
    {
        return Ok(rewritten);
    }
    Ok(out)
}

#[inline(never)]
fn rewrite_net_call(
    name: &str,
    args: &[String],
    out: &mut String,
    safe: bool,
) -> Result<bool, &'static str> {
    if net_signature(name).is_none() || !take_function_namespace(out, "NET") {
        return Ok(false);
    }
    let safe = take_function_namespace(out, "SAFE") || safe;
    out.push_str(&net_builtin(name, args, safe).ok_or("invalid NET function arguments")?);
    Ok(true)
}

fn net_signature(name: &str) -> Option<&'static [&'static str]> {
    const STRING: &str = "'VARCHAR'";
    const BYTES: &str = "'BLOB'";
    const INTEGER: &str = "'TINYINT','SMALLINT','INTEGER','BIGINT'";
    match name {
        "IP_FROM_STRING" | "SAFE_IP_FROM_STRING" | "HOST" | "PUBLIC_SUFFIX" | "REG_DOMAIN" => {
            Some(&[STRING])
        }
        "IP_TO_STRING" | "IPV4_TO_INT64" => Some(&[BYTES]),
        "IPV4_FROM_INT64" => Some(&[INTEGER]),
        "IP_NET_MASK" => Some(&[INTEGER, INTEGER]),
        "IP_TRUNC" => Some(&[BYTES, INTEGER]),
        _ => None,
    }
}

fn net_builtin(name: &str, args: &[String], safe: bool) -> Option<String> {
    let types = net_signature(name)?;
    if args.len() != types.len() {
        return None;
    }
    let safe = safe
        && !matches!(
            name,
            "SAFE_IP_FROM_STRING" | "HOST" | "PUBLIC_SUFFIX" | "REG_DOMAIN"
        );
    let mut values = Vec::new();
    let mut fields = Vec::new();
    let mut checks = Vec::new();
    for (index, (arg, ty)) in args.iter().zip(types).enumerate() {
        let field = format!("__bq_net_args.v{index}");
        let arg = if arg.trim().eq_ignore_ascii_case("NULL") {
            let cast = if *ty == "'BLOB'" {
                "BLOB"
            } else if *ty == "'VARCHAR'" {
                "VARCHAR"
            } else {
                "BIGINT"
            };
            format!("CAST(NULL AS {cast})")
        } else {
            arg.clone()
        };
        values.push(format!("v{index} := ({arg})"));
        checks.push(format!("typeof({field}) IN ({ty})"));
        fields.push(field);
    }
    let call = format!(
        "bq_net_{}{}({})",
        if safe { "safe_" } else { "" },
        name.to_ascii_lowercase(),
        fields.join(", ")
    );
    Some(format!(
        "list_transform([struct_pack({})], lambda __bq_net_args: CASE WHEN {} THEN {call} ELSE error('Invalid NET function argument type') END)[1]",
        values.join(", "),
        checks.join(" AND ")
    ))
}

/// Emits context-independent scalar builtins shared by both SQL frontends.
pub fn scalar_builtin(name: &str, args: &[String], ident_quote: char) -> Option<String> {
    let name = name.to_ascii_lowercase();
    if let Some(function) = name.strip_prefix("net.") {
        return net_builtin(&function.to_ascii_uppercase(), args, false);
    }
    match (name.as_str(), args) {
        ("json_array", values) => {
            let values = values
                .iter()
                .map(|value| {
                    format!("bq_internal.{ident_quote}to_json_value{ident_quote}({value})")
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Some(format!("json_array({values})"));
        }
        ("left", [value, length]) => return Some(format!("bq_substr({value}, 1, {length})")),
        ("right", [value, length]) => {
            return Some(format!("bq_substr({value}, -({length}), {length})"));
        }
        ("chr", [value]) => {
            return Some(format!(
                "list_extract(list_transform([{value}], lambda v: CASE WHEN v = 0 THEN '' ELSE chr(CAST(v AS INTEGER)) END), 1)"
            ));
        }
        ("to_hex", [value]) => return Some(format!("lower(hex({value}))")),
        ("to_json", [value]) => {
            return Some(format!(
                "bq_internal.{ident_quote}to_json_value{ident_quote}({value})"
            ));
        }
        ("json_type", [value]) => {
            return Some(format!(
                "bq_internal.{ident_quote}json_kind{ident_quote}({value})"
            ));
        }
        ("lax_int64" | "lax_float64", [value]) => {
            return Some(format!(
                "bq_internal.{ident_quote}{name}{ident_quote}({value})"
            ));
        }
        ("json_value" | "json_extract_scalar", [value]) => {
            return Some(format!(
                "bq_internal.{ident_quote}json_value{ident_quote}({value}, '$')"
            ));
        }
        ("json_value", [value, path]) => {
            return Some(format!(
                "bq_internal.{ident_quote}json_value{ident_quote}({value}, {path})"
            ));
        }
        ("json_extract_scalar", [value, path]) => {
            return Some(format!(
                "bq_internal.{ident_quote}json_value{ident_quote}({value}, bq_json_legacy_path({path}))"
            ));
        }
        _ => {}
    }
    if name == "regexp_instr" && (2..=5).contains(&args.len()) {
        let mut values = args.join(", ");
        for default in &["1", "1", "0"][args.len() - 2..] {
            values.push_str(", ");
            values.push_str(default);
        }
        return Some(format!("bq_regexp_instr({values})"));
    }
    if let [value] = args {
        match name.as_str() {
            "normalize" => return Some(format!("bq_normalize({value}, 'NFC')")),
            "normalize_and_casefold" => {
                return Some(format!("bq_normalize_casefold({value}, 'NFC')"));
            }
            "to_base32" => return Some(format!("bq_bytes_to_string({value}, 'base32')")),
            "from_base32" => return Some(format!("bq_string_to_bytes({value}, 'base32')")),
            _ => {}
        }
    }
    let function = match (name.as_str(), args.len()) {
        ("ascii" | "unicode" | "reverse", 1) => format!("bq_scalar_{name}"),
        ("translate", 3) => "bq_scalar_translate".into(),
        (
            "bit_count"
            | "soundex"
            | "to_code_points"
            | "code_points_to_string"
            | "code_points_to_bytes",
            1,
        )
        | ("trim" | "ltrim" | "rtrim", 1 | 2)
        | ("edit_distance" | "regexp_contains" | "regexp_match", 2)
        | ("regexp_replace", 3) => format!("bq_{name}"),
        ("safe_convert_bytes_to_string", 1) => "bq_safe_utf8".into(),
        _ => return None,
    };
    Some(format!("{function}({})", args.join(", ")))
}

struct FunctionDispatch<'a, 'b> {
    upper: &'a str,
    args: &'a [String],
    hll: bool,
    kll: bool,
    safe: bool,
    sql: &'a str,
    chars: &'a [char],
    out: &'a str,
    next: usize,
    end: usize,
    window: bool,
    safe_stat_operand: bool,
    depth: usize,
    names: &'a mut RewriteNames<'b>,
    i: &'a mut usize,
}

#[inline(never)]
fn rewrite_function_dispatch(
    context: FunctionDispatch<'_, '_>,
) -> Result<(String, bool), &'static str> {
    let FunctionDispatch {
        upper,
        args,
        hll,
        kll,
        mut safe,
        sql,
        chars,
        out,
        next,
        end,
        window,
        safe_stat_operand,
        depth,
        names,
        i,
    } = context;
    let alias = (kll
        && matches!(
            upper,
            "INIT_DOUBLE"
                | "EXTRACT_DOUBLE"
                | "EXTRACT_POINT_DOUBLE"
                | "MERGE_DOUBLE"
                | "MERGE_POINT_DOUBLE"
        ))
    .then(|| upper.replace("DOUBLE", "FLOAT64"));
    let upper = alias.as_deref().unwrap_or(upper);
    if let Some(value) = scalar_builtin(upper, args, '`') {
        return Ok((value, safe));
    }
    let value = match (upper, args) {
        (function @ ("LAG" | "LEAD"), [value]) if window => format!("{function}({value})"),
        (function @ ("LAG" | "LEAD"), [value, offset, rest @ ..]) if window && rest.len() <= 1 => {
            let default = rest.first().map_or(String::new(), |v| format!(", {v}"));
            let arg = names.get(false)?;
            format!(
                "{function}({value}, list_extract(list_transform([({offset})], lambda {arg}: CASE WHEN {arg} IS NULL THEN error('The offset to the function {function} must not be null') WHEN {arg} < 0 THEN error('The offset to the function {function} must not be negative') ELSE {arg} END), 1){default})"
            )
        }
        ("NTH_VALUE", [value, n]) if window => {
            let (n, modifier) = if let Some((n, "")) = clause(n, "IGNORE NULLS") {
                (n, " IGNORE NULLS")
            } else if let Some((n, "")) = clause(n, "RESPECT NULLS") {
                (n, " RESPECT NULLS")
            } else {
                (n.as_str(), "")
            };
            let arg = names.get(false)?;
            format!(
                "NTH_VALUE({value}, list_extract(list_transform([({n})], lambda {arg}: CASE WHEN {arg} IS NULL THEN error('The N value for the NthValue function must not be NULL') WHEN {arg} <= 0 THEN error('The N value for the NthValue function must be positive') ELSE {arg} END), 1){modifier})"
            )
        }
        ("NTILE", [n]) if window => {
            let arg = names.get(false)?;
            format!(
                "NTILE(list_extract(list_transform([({n})], lambda {arg}: CASE WHEN {arg} IS NULL THEN error('The N value (number of buckets) for the NTILE function must not be NULL') WHEN {arg} <= 0 THEN error('The N value (number of buckets) for the NTILE function must be positive') ELSE {arg} END), 1))"
            )
        }
        (
            name @ ("EXTRACT_RELATIVE_RANK_INT64"
            | "EXTRACT_RELATIVE_RANK_UINT64"
            | "EXTRACT_RELATIVE_RANK_FLOAT64"
            | "EXTRACT_RELATIVE_RANK_DOUBLE"
            | "MERGE_RELATIVE_RANK_INT64"
            | "MERGE_RELATIVE_RANK_UINT64"
            | "MERGE_RELATIVE_RANK_FLOAT64"
            | "MERGE_RELATIVE_RANK_DOUBLE"),
            [sketch, value, rest @ ..],
        ) if kll => {
            let value = kll_named_argument(value, "value")?;
            let rank = match rest {
                [] => "'FRACTION_LESS_THAN'",
                [rank] => kll_named_argument(rank, "rank_type")?,
                _ => return Err("invalid KLL rank arguments"),
            };
            let typ = if name.ends_with("UINT64") {
                "uint64"
            } else if name.ends_with("INT64") {
                "int64"
            } else {
                "float64"
            };
            let sketch = if name.starts_with("MERGE_") {
                format!("bq_kll_merge_partial({sketch})")
            } else {
                sketch.clone()
            };
            format!("bq_kll_extract_relative_rank_{typ}({sketch}, {value}, {rank})")
        }
        ("EXTRACT", [arg]) if hll => {
            if safe {
                safe = false;
                format!(
                    "list_transform([{arg}], lambda v: CASE WHEN v IS NULL THEN CAST(0 AS BIGINT) ELSE bq_hll_safe_extract(v) END)[1]"
                )
            } else {
                format!("coalesce(bq_hll_extract({arg}), CAST(0 AS BIGINT))")
            }
        }
        ("INIT", [arg]) if hll => format!("bq_hll_init({arg}, 15)"),
        ("INIT", [arg, precision]) if hll => format!("bq_hll_init({arg}, {precision})"),
        (name @ ("MERGE" | "MERGE_PARTIAL"), [arg]) if hll => {
            format!("bq_hll_{}({arg})", name.to_ascii_lowercase())
        }
        (
            name @ ("EXTRACT_INT64"
            | "EXTRACT_UINT64"
            | "EXTRACT_FLOAT64"
            | "EXTRACT_POINT_INT64"
            | "EXTRACT_POINT_UINT64"
            | "EXTRACT_POINT_FLOAT64"),
            [sketch, arg],
        ) if kll => format!("bq_kll_{}({sketch}, {arg})", name.to_ascii_lowercase()),
        (name @ ("INIT_INT64" | "INIT_UINT64" | "INIT_FLOAT64"), [value]) if kll => {
            format!("bq_kll_{}({value})", name.to_ascii_lowercase())
        }
        (name @ ("INIT_INT64" | "INIT_UINT64" | "INIT_FLOAT64"), [value, precision]) if kll => {
            if let Some((label, weight)) = precision.split_once("=>") {
                if !label.trim().eq_ignore_ascii_case("weight") {
                    return Err("invalid KLL named argument");
                }
                format!(
                    "bq_kll_{}({value}, 1000, {})",
                    name.to_ascii_lowercase(),
                    weight.trim()
                )
            } else {
                format!("bq_kll_{}({value}, {precision})", name.to_ascii_lowercase())
            }
        }
        (name @ ("INIT_INT64" | "INIT_UINT64" | "INIT_FLOAT64"), [value, precision, weight])
            if kll =>
        {
            let (label, weight) = weight.split_once("=>").ok_or("KLL weight must be named")?;
            if !label.trim().eq_ignore_ascii_case("weight") || precision.contains("=>") {
                return Err("invalid KLL named argument");
            }
            format!(
                "bq_kll_{}({value}, {precision}, {})",
                name.to_ascii_lowercase(),
                weight.trim()
            )
        }
        ("MERGE_PARTIAL", [sketch]) if kll => format!("bq_kll_merge_partial({sketch})"),
        (
            name @ ("MERGE_INT64"
            | "MERGE_UINT64"
            | "MERGE_FLOAT64"
            | "MERGE_POINT_INT64"
            | "MERGE_POINT_UINT64"
            | "MERGE_POINT_FLOAT64"),
            [sketch, arg],
        ) if kll => {
            let extract = name.replacen("MERGE", "extract", 1).to_ascii_lowercase();
            format!("bq_kll_{extract}(bq_kll_merge_partial({sketch}), {arg})")
        }
        ("CURRENT_DATE" | "CURRENT_TIME" | "CURRENT_DATETIME", [])
            if time_zone::sql().is_some() =>
        {
            let zone = time_zone::sql().unwrap();
            let local = format!("make_timestamp(bq_timezone_local(epoch_us(now()), {zone}))");
            match upper {
                "CURRENT_DATE" => format!("CAST({local} AS DATE)"),
                "CURRENT_TIME" => format!("CAST({local} AS TIME)"),
                _ => local,
            }
        }
        ("CURRENT_DATE", []) => "CAST(make_timestamp(epoch_us(now())) AS DATE)".into(),
        ("CURRENT_TIME", []) => "CAST(make_timestamp(epoch_us(now())) AS TIME)".into(),
        ("CURRENT_DATETIME", []) => "make_timestamp(epoch_us(now()))".into(),
        ("CURRENT_TIMESTAMP", []) => "now()".into(),
        ("CURRENT_DATE" | "CURRENT_TIME" | "CURRENT_DATETIME", [zone]) => {
            let value = format!("make_timestamp(bq_timezone_local(epoch_us(now()), {zone}))");
            match upper {
                "CURRENT_DATE" => format!("CAST({value} AS DATE)"),
                "CURRENT_TIME" => format!("CAST({value} AS TIME)"),
                _ => value,
            }
        }
        ("DATE", [value]) => {
            let binding = names.get(false)?;
            let epoch = format!("epoch_us(TRY_CAST({binding} AS TIMESTAMPTZ))");
            let local = time_zone::sql().map_or(epoch.clone(), |zone| {
                format!("bq_timezone_local({epoch}, {zone})")
            });
            format!(
                "list_extract(list_transform([({value})], lambda {binding}: CASE WHEN typeof({binding}) = 'TIMESTAMP WITH TIME ZONE' THEN CAST(make_timestamp({local}) AS DATE) ELSE CAST({binding} AS DATE) END), 1)"
            )
        }
        ("TIME", [value]) if time_zone::sql().is_some() => {
            let zone = time_zone::sql().unwrap();
            format!(
                "(SELECT CASE WHEN typeof(v) = 'TIMESTAMP WITH TIME ZONE' THEN CAST(make_timestamp(bq_timezone_local(epoch_us(TRY_CAST(v AS TIMESTAMPTZ)), {zone})) AS TIME) ELSE CAST(v AS TIME) END FROM (SELECT {value} AS v))"
            )
        }
        ("TIME", [value]) => format!(
            "(SELECT CASE WHEN typeof(v) = 'TIMESTAMP WITH TIME ZONE' THEN CAST(CAST(v AS DATETIME) AS TIME) ELSE CAST(v AS TIME) END FROM (SELECT {value} AS v))"
        ),
        ("DATETIME", [value]) if time_zone::sql().is_some() => {
            let zone = time_zone::sql().unwrap();
            format!(
                "(SELECT CASE WHEN typeof(v) = 'TIMESTAMP WITH TIME ZONE' THEN make_timestamp(bq_timezone_local(epoch_us(TRY_CAST(v AS TIMESTAMPTZ)), {zone})) ELSE CAST(v AS DATETIME) END FROM (SELECT {value} AS v))"
            )
        }
        ("DATETIME", [value]) => format!("CAST({value} AS DATETIME)"),
        ("TIMESTAMP", [value]) => {
            let parsed = if let Some(zone) = time_zone::sql() {
                timestamp_from_micros(&format!(
                    "bq_parse_timestamp_zone(CAST({value} AS VARCHAR), {zone})"
                ))
            } else {
                timestamp_from_micros(&format!("bq_parse_timestamp(CAST({value} AS VARCHAR))"))
            };
            if let Some(zone) = time_zone::sql() {
                let civil = timestamp_from_micros(&format!(
                    "bq_timezone_utc(epoch_us(CAST({value} AS DATETIME)), {zone})"
                ));
                format!(
                    "CASE WHEN typeof({value}) = 'VARCHAR' THEN {parsed} WHEN typeof({value}) = 'TIMESTAMP WITH TIME ZONE' THEN CAST({value} AS TIMESTAMPTZ) ELSE {civil} END"
                )
            } else {
                format!(
                    "CASE WHEN typeof({value}) = 'VARCHAR' THEN {parsed} ELSE CAST({value} AS TIMESTAMPTZ) END"
                )
            }
        }
        ("DATE", [year, month, day]) => format!("make_date({year}, {month}, {day})"),
        ("TIME", [hour, minute, second]) => {
            format!("make_time({hour}, {minute}, {second})")
        }
        ("DATE" | "TIME", [value, zone]) => {
            format!(
                "CAST(make_timestamp(bq_timezone_local(epoch_us(CAST({value} AS TIMESTAMPTZ)), {zone})) AS {upper})"
            )
        }
        ("TIMESTAMP", [value, zone]) => timestamp_from_micros(&format!(
            "bq_timezone_utc(epoch_us(CAST({value} AS DATETIME)), {zone})"
        )),
        ("DATETIME", [date, time]) => {
            format!(
                "CASE WHEN typeof({time}) = 'TIME' THEN CAST({date} AS DATE) + CAST({time} AS TIME) ELSE make_timestamp(bq_timezone_local(epoch_us(CAST({date} AS TIMESTAMPTZ)), CAST({time} AS VARCHAR))) END"
            )
        }
        ("DATETIME", [year, month, day, hour, minute, second]) => {
            format!("make_timestamp({year}, {month}, {day}, {hour}, {minute}, {second})")
        }
        ("ABS" | "SIGN", [value]) => {
            let name = upper.to_ascii_lowercase();
            let upper_value = value.to_ascii_uppercase();
            if upper_value.contains("WINDOW_NUMERIC_SUM") {
                format!("list_transform([{value}], lambda v: bq_internal.`big_{name}`(v))[1]")
            } else if stat_aggregation::has_checked_binary(&upper_value)
                || ["COVAR_POP(", "COVAR_SAMP(", "CORR("]
                    .iter()
                    .any(|function| upper_value.contains(function))
            {
                if upper == "SIGN" {
                    format!(
                        "list_transform([CAST({value} AS DOUBLE)], lambda v: CASE WHEN isnan(v) THEN v ELSE CAST(sign(v) AS DOUBLE) END)[1]"
                    )
                } else {
                    format!("abs(CAST({value} AS DOUBLE))")
                }
            } else if value.starts_with("CAST(list_transform([struct_pack(")
                && value.ends_with(" AS DOUBLE)")
            {
                format!("CAST({name}({value}) AS DOUBLE)")
            } else if value.starts_with("CAST(list_transform([struct_pack(")
                && value.ends_with(" AS BIGINT)")
            {
                format!("CAST({name}({value}) AS BIGINT)")
            } else if value.starts_with("list_transform([struct_pack(")
                && let Some((prefix, body)) = value.rsplit_once("], lambda bq_values: ")
                && let Some(body) = body.strip_suffix(")[1]")
            {
                format!(
                    "list_extract({prefix}], lambda bq_values: bq_internal.`big_{name}`({body})), 1)"
                )
            } else {
                format!("bq_internal.`big_{name}`({value})")
            }
        }
        ("ROUND" | "TRUNC" | "FLOOR" | "CEIL" | "CEILING", [value]) => {
            format!("bq_internal.`big_{}`({value})", upper.to_ascii_lowercase())
        }
        ("TRUNC", [value, places]) => format!("bq_internal.`big_trunc`({value}, {places})"),
        ("ROUND", [value, places]) => {
            let places = places.trim();
            let literal = places.parse::<i64>().is_ok_and(|n| (-38..=38).contains(&n))
                || places
                    .trim_start_matches(['+', '-'])
                    .strip_prefix("CAST(")
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(|s| clause(s, "AS"))
                    .is_some_and(|(value, typ)| {
                        typ.eq_ignore_ascii_case("BIGINT")
                            && value
                                .trim()
                                .parse::<i64>()
                                .is_ok_and(|n| (0..=38).contains(&n))
                    });
            let name = if literal { "round" } else { "round_variable" };
            format!("bq_internal.`big_{name}`({value}, {places})")
        }
        ("ROUND", [value, places, mode]) => {
            format!("bq_internal.`big_round`({value}, {places}, {mode})")
        }
        ("MIN" | "MAX", [arg])
            if !window
                && (clause(arg, "HAVING MAX").is_some() || clause(arg, "HAVING MIN").is_some()) =>
        {
            let (value, key, key_direction) = if let Some((value, key)) = clause(arg, "HAVING MAX")
            {
                (value, key, "DESC")
            } else {
                let (value, key) = clause(arg, "HAVING MIN").unwrap();
                (value, key, "ASC")
            };
            let value_direction = if upper == "MIN" { "ASC" } else { "DESC" };
            format!(
                "CASE WHEN typeof(first({key})) IN ('FLOAT', 'DOUBLE') AND count_if(isnan(TRY_CAST({key} AS DOUBLE))) > 0 THEN NULL ELSE (arg_min(struct_pack(v := {value}), create_sort_key(bq_internal.`orderable`({key}, {key}), '{key_direction} NULLS LAST', CASE WHEN typeof({value}) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST({value} AS DOUBLE)) THEN 0 ELSE 1 END, 'ASC NULLS LAST', bq_internal.`orderable`({value}, {value}), '{value_direction} NULLS LAST')) FILTER (WHERE {key} IS NOT NULL)).v END"
            )
        }
        ("SUM" | "AVG" | "MIN" | "MAX", [value])
            if window
                && (upper == "SUM"
                    || !["big_sum`(", "big_avg`(", "big_min`(", "big_max`("]
                        .iter()
                        .any(|name| value.contains(name))) =>
        {
            let finish = window_clause_end(chars, next)?;
            let clause: String = chars[next..finish].iter().collect();
            let clause = rewrite_functions_nested(&clause, depth + 1, names)?;
            *i = finish;
            let distinct = starts_distinct(value);
            let value = if distinct {
                value.trim_start()[8..].trim_start()
            } else {
                value
            };
            let qualifier = if distinct { "DISTINCT " } else { "" };
            let input = if upper == "MIN" {
                format!("bq_internal.`window_min_range_input`({value})")
            } else if upper == "MAX" {
                format!("bq_internal.`window_max_input`({value})")
            } else if upper == "AVG" {
                format!("bq_internal.`window_avg_input`({value})")
            } else {
                format!("bq_internal.`window_numeric_input`({value})")
            };
            if upper == "SUM"
                && ["big_sum`(", "big_avg`(", "big_min`(", "big_max`("]
                    .iter()
                    .any(|name| value.contains(name))
            {
                format!("cast_to_type(SUM({qualifier}{value}) {clause}, {value})")
            } else if upper == "MIN" {
                format!(
                    "bq_internal.`window_min_result`({value}, MIN({qualifier}{input}) {clause})"
                )
            } else if upper == "AVG" {
                format!(
                    "bq_internal.`window_numeric_avg`({value}, AVG({qualifier}{input}) {clause}, SUM({qualifier}{input}) {clause}, COUNT({qualifier}{input}) {clause})"
                )
            } else {
                let result = if upper == "SUM" {
                    "window_numeric_sum"
                } else {
                    "window_max_result"
                };
                format!("bq_internal.`{result}`({value}, {upper}({qualifier}{input}) {clause})")
            }
        }
        ("COUNTIF", [value]) => {
            if starts_distinct(value) {
                let value = value.trim_start()[8..].trim_start();
                format!(
                    "COUNT(DISTINCT CASE WHEN bq_internal.`countif_bool`({value}) THEN TRUE END)"
                )
            } else {
                format!("COUNT(CASE WHEN bq_internal.`countif_bool`({value}) THEN 1 END)")
            }
        }
        ("SUM" | "AVG" | "MIN" | "MAX", [value])
            if !window
                && !sql.to_ascii_uppercase().contains("PIVOT")
                && starts_distinct(value)
                && !chars.get(next..next + 6).is_some_and(|c| {
                    c.iter().collect::<String>().eq_ignore_ascii_case("FILTER")
                }) =>
        {
            format!(
                "bq_internal.`big_{}_distinct`({})",
                upper.to_ascii_lowercase(),
                value.trim_start()[8..].trim_start()
            )
        }
        ("SUM" | "AVG" | "MIN" | "MAX", [value])
            if !window
                && !sql.to_ascii_uppercase().contains("PIVOT")
                && !starts_distinct(value)
                && !chars.get(next..next + 6).is_some_and(|c| {
                    c.iter().collect::<String>().eq_ignore_ascii_case("FILTER")
                }) =>
        {
            format!("bq_internal.`big_{}`({value})", upper.to_ascii_lowercase())
        }
        ("SUM" | "AVG" | "MIN" | "MAX", [value]) => format!("{upper}({value})"),
        ("BYTE_LENGTH" | "OCTET_LENGTH", [value]) => {
            format!("bq_internal.`byte_length`({value})")
        }
        ("LENGTH" | "CHAR_LENGTH" | "CHARACTER_LENGTH", [value]) => {
            format!("bq_scalar_length({value})")
        }
        ("FROM_PROTO", [value]) => format!("bq_from_proto_primitive({value})"),
        ("STRING_TO_BYTES", [value, encoding]) => {
            format!("bq_string_to_bytes({value}, {encoding})")
        }
        ("SPLIT_SUBSTR", [value, delimiter, start]) => {
            format!("bq_split_substr({value}, {delimiter}, {start}, 9223372036854775807)")
        }
        ("SPLIT_SUBSTR", [value, delimiter, start, count]) => {
            format!("bq_split_substr({value}, {delimiter}, {start}, {count})")
        }
        (name @ ("SEC" | "CSC" | "SECH" | "CSCH" | "COTH" | "COT"), [value]) => format!(
            "bq_scalar_{}(CAST({value} AS DOUBLE))",
            name.to_ascii_lowercase()
        ),
        ("BIT_LENGTH", [value]) => format!("(bq_internal.`byte_length`({value}) * 8)"),
        ("TYPEOF", [value]) => format!("bq_type_name(typeof({value}))"),
        ("RANGE", [start, end]) => format!("bq_internal.`make_range`({start}, {end})"),
        ("BIT_AND" | "BIT_OR" | "BIT_XOR", args @ [_, ..]) if args.len() <= 2 => {
            let arg = &args[0];
            let mode = args
                .get(1)
                .map(|arg| {
                    let (name, value) =
                        arg.split_once("=>").ok_or("mode argument must be named")?;
                    if !name.trim().eq_ignore_ascii_case("mode") || value.trim().is_empty() {
                        return Err("invalid bitwise aggregate mode");
                    }
                    Ok(value.trim())
                })
                .transpose()?;
            let arg = arg.trim();
            let (distinct, arg) = if arg
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("DISTINCT"))
                && arg.as_bytes().get(8).is_some_and(u8::is_ascii_whitespace)
            {
                (true, arg[8..].trim())
            } else {
                (false, arg)
            };
            if distinct && window {
                return Err("DISTINCT is unsupported for window bit aggregates");
            }
            let (value, filter) = clause(arg, "WHERE").map_or((arg, None), |(value, filter)| {
                (value.trim(), Some(filter.trim()))
            });
            if filter.is_some() && window {
                return Err("WHERE is unsupported for window bit aggregates");
            }
            let value = if value.eq_ignore_ascii_case("NULL") {
                if mode.is_some() {
                    "CAST(NULL AS BLOB)"
                } else {
                    "CAST(NULL AS BIGINT)"
                }
            } else {
                value
            };
            let value = filter.map_or_else(
                || value.to_string(),
                |filter| format!("CASE WHEN ({filter}) THEN ({value}) END"),
            );
            if let Some(mode) = mode {
                return Ok((
                    format!(
                        "bq_{}_bytes_mode({}{value}, {mode})",
                        upper.to_ascii_lowercase(),
                        if distinct { "DISTINCT " } else { "" }
                    ),
                    safe,
                ));
            }
            if !window && pivot_names::inside_pivot(out) {
                return Ok((
                    format!(
                        "{upper}({}{value})",
                        if distinct { "DISTINCT " } else { "" }
                    ),
                    safe,
                ));
            }
            let suffix = if distinct { "_distinct_agg" } else { "_agg" };
            format!(
                "bq_internal.`{}{suffix}`({value})",
                upper.to_ascii_lowercase()
            )
        }
        (function @ ("LPAD" | "RPAD"), [value, length]) => {
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS VARCHAR)".into()
            } else {
                value.clone()
            };
            format!(
                "bq_scalar_{}({value}, {length})",
                function.to_ascii_lowercase()
            )
        }
        (function @ ("LPAD" | "RPAD"), [value, length, pattern]) => {
            let value_null = value.trim().eq_ignore_ascii_case("NULL");
            let pattern_null = pattern.trim().eq_ignore_ascii_case("NULL");
            let typed_value = if value_null && pattern_null {
                "CAST(NULL AS VARCHAR)".into()
            } else if value_null {
                format!("cast_to_type(NULL, {pattern})")
            } else {
                value.clone()
            };
            let typed_pattern = if pattern_null {
                format!("cast_to_type(NULL, {typed_value})")
            } else {
                pattern.clone()
            };
            format!(
                "bq_scalar_{}({typed_value}, {length}, {typed_pattern})",
                function.to_ascii_lowercase()
            )
        }
        ("LOWER" | "LCASE", [value]) => format!("bq_internal.`lower_case`({value})"),
        ("UPPER" | "UCASE", [value]) => format!("bq_internal.`upper_case`({value})"),
        ("SAFE_DIVIDE", [a, b])
            if [a, b].iter().any(|v| {
                let upper = v.to_ascii_uppercase();
                upper.contains("OVER(")
                    || upper.contains("OVER (")
                    || upper.contains("BIG_SUM")
                    || upper.contains("COUNT(")
            }) =>
        {
            format!(
                "list_transform([struct_pack(a := {a}, b := {b})], lambda v: bq_internal.`safe_divide`(v.a, v.b))[1]"
            )
        }
        ("SAFE_DIVIDE", [a, b]) => format!("bq_internal.`safe_divide`({a}, {b})"),
        ("ST_ASGEOJSON", [value]) => format!("CAST(ST_ASGEOJSON({value}) AS VARCHAR)"),
        ("SAFE_ADD", [a, b]) => format!("bq_internal.`safe_add`({a}, {b})"),
        ("SAFE_SUBTRACT", [a, b]) => format!("bq_internal.`safe_subtract`({a}, {b})"),
        ("SAFE_MULTIPLY", [a, b]) => format!("bq_internal.`safe_multiply`({a}, {b})"),
        ("PARSE_NUMERIC", [a]) => format!(
            "CAST((bq_internal.`big_cast`({a}, {safe}, true, true)).__bq_bignumeric AS DECIMAL(38,9))"
        ),
        ("PARSE_BIGNUMERIC", [a]) => {
            format!("bq_internal.`big_cast`({a}, {safe}, true, false)")
        }
        ("SAFE_NEGATE", [a]) => format!("bq_internal.`safe_subtract`(0, {a})"),
        ("DIV", [a, b]) => format!(
            "bq_internal.`{}`({a}, {b})",
            if safe { "safe_div" } else { "big_div" }
        ),
        ("MOD", [a, b]) => {
            let literal = b
                .trim()
                .strip_prefix("CAST(")
                .and_then(|s| s.strip_suffix(" AS BIGINT)"));
            let context = out.to_ascii_uppercase();
            let partition = context
                .rfind("PARTITION BY")
                .is_some_and(|p| context.rfind("ORDER BY").is_none_or(|o| p > o));
            if partition
                && literal
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .is_some_and(|n| n != 0)
            {
                format!("main.`%`({a}, {b})")
            } else {
                format!("bq_internal.`big_mod`({a}, {b})")
            }
        }
        ("OFFSET" | "SAFE_OFFSET", [n]) => {
            format!("greatest({n} + 1, 0)")
        }
        ("ORDINAL" | "SAFE_ORDINAL", [n]) => {
            format!("greatest({n}, 0)")
        }
        ("SUBSTR" | "SUBSTRING", [value, position]) => {
            format!("bq_substr({value}, {position}, 9223372036854775807)")
        }
        ("SUBSTR" | "SUBSTRING", [value, position, length]) => format!(
            "CASE WHEN {value} IS NULL OR {position} IS NULL OR {length} IS NULL THEN NULL WHEN {length} < 0 THEN {} ELSE bq_substr({value}, {position}, {length}) END",
            if safe {
                "NULL"
            } else {
                "error('Negative substring length')"
            }
        ),
        ("LAST_DAY", [value]) => format!("last_day({value})"),
        ("LAST_DAY", [value, part]) => last_day(value, part)?,
        ("PARSE_TIMESTAMP", [fmt, value]) => parse_timestamp(
            fmt,
            value,
            time_zone::sql().as_deref().unwrap_or("'UTC'"),
            safe,
        ),
        ("PARSE_TIMESTAMP", [fmt, value, zone]) => parse_timestamp(fmt, value, zone, safe),
        (kind @ ("PARSE_DATE" | "PARSE_TIME" | "PARSE_DATETIME"), [fmt, value]) => {
            let ty = match kind {
                "PARSE_DATE" => "DATE",
                "PARSE_TIME" => "TIME",
                _ => "DATETIME",
            };
            let parsed = temporal_parse(fmt, value, kind != "PARSE_TIME", safe);
            format!("CAST({parsed} AS {ty})")
        }
        ("UNIX_DATE", [date]) => format!("date_diff('day', DATE '1970-01-01', {date})"),
        ("DATE_FROM_UNIX_DATE", [days]) => {
            format!("(DATE '1970-01-01' + CAST({days} AS INTEGER))")
        }
        ("UNIX_MILLIS", [value]) => format!(
            "((epoch_us({value}) // 1000) - CASE WHEN epoch_us({value}) < 0 AND epoch_us({value}) % 1000 <> 0 THEN 1 ELSE 0 END)"
        ),
        ("UNIX_MICROS", [value]) => format!("epoch_us({value})"),
        (unit @ ("TIMESTAMP_SECONDS" | "TIMESTAMP_MILLIS" | "TIMESTAMP_MICROS"), [value]) => {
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
            let local = if let Some(zone) = time_zone::sql() {
                format!("make_timestamp(bq_timezone_local(epoch_us({value}), {zone}))")
            } else {
                format!("make_timestamp(epoch_us({value}))")
            };
            let binding = names.get(false)?;
            format!(
                "list_extract(list_transform([({local})], lambda {binding}: {}), 1)",
                civil_format(&binding, fmt)
            )
        }
        ("FORMAT_TIMESTAMP", [fmt, value, zone]) => {
            let binding = names.get(false)?;
            format!(
                "list_extract(list_transform([make_timestamp(bq_timezone_local(epoch_us({value}), {zone}))], lambda {binding}: {}), 1)",
                civil_format(&binding, fmt)
            )
        }
        ("TO_JSON_STRING", [value]) | ("TO_JSON_STRING", [value, _]) => {
            let pretty = args.get(1).map_or("FALSE", String::as_str);
            let binding = names.get(false)?;
            let encoded = names.get(true)?;
            format!(
                "list_extract(list_transform([struct_pack(v := {value}, p := {pretty})], lambda {binding}: list_extract(list_transform([bq_json_stringify(COALESCE(CAST(to_json({binding}.v) AS VARCHAR), 'null'), typeof({binding}.v))], lambda {encoded}: CASE WHEN {binding}.p IS NULL THEN NULL WHEN {encoded} IN ('0.0', '-0.0') THEN '0' WHEN {binding}.p THEN bq_json_pretty({encoded}) ELSE {encoded} END), 1)), 1)"
            )
        }
        ("JSON_OBJECT", values) => {
            if values.len() % 2 != 0 {
                return Err("JSON_OBJECT requires key-value pairs");
            }
            let base = names.get(false)?;
            let bindings: Vec<_> = values
                .iter()
                .enumerate()
                .map(|(i, value)| format!("{value} AS {base}_{i}"))
                .collect();
            let (keys, vals) = if values.len() == 2 {
                let key = format!("{base}_0");
                let val = format!("{base}_1");
                (
                    format!(
                        "CASE WHEN ends_with(typeof({key}), '[]') THEN CAST(bq_internal.`to_json_value`({key}) AS VARCHAR) ELSE CAST(json_array({key}) AS VARCHAR) END"
                    ),
                    format!(
                        "CASE WHEN ends_with(typeof({key}), '[]') THEN CAST(bq_internal.`to_json_value`({val}) AS VARCHAR) ELSE CAST(json_array(bq_internal.`to_json_value`({val})) AS VARCHAR) END"
                    ),
                )
            } else {
                let keys = (0..values.len())
                    .step_by(2)
                    .map(|i| format!("{base}_{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let vals = (1..values.len())
                    .step_by(2)
                    .map(|i| format!("bq_internal.`to_json_value`({base}_{i})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    format!("CAST(json_array({keys}) AS VARCHAR)"),
                    format!("CAST(json_array({vals}) AS VARCHAR)"),
                )
            };
            let valid_keys = (0..values.len())
                .step_by(2)
                .map(|i| {
                    if values.len() == 2 {
                        format!(r#"typeof({base}_{i}) IN ('VARCHAR', 'VARCHAR[]', '"NULL"')"#)
                    } else {
                        format!(r#"typeof({base}_{i}) IN ('VARCHAR', '"NULL"')"#)
                    }
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            let call = format!("CAST(bq_json_object({keys}, {vals}) AS JSON)");
            let call = if safe { format!("TRY({call})") } else { call };
            let invalid = if safe {
                "NULL"
            } else {
                "error('JSON_OBJECT keys must be strings')"
            };
            let query = if valid_keys.is_empty() {
                call
            } else {
                format!("CASE WHEN {valid_keys} THEN {call} ELSE {invalid} END")
            };
            if bindings.is_empty() {
                query
            } else {
                format!("(SELECT {query} FROM (SELECT {}))", bindings.join(", "))
            }
        }
        ("FLOAT", [value]) | ("FLOAT", [value, _]) => {
            let mode = if let Some(option) = args.get(1) {
                let (label, mode) = option.split_once("=>").ok_or("invalid FLOAT option")?;
                if !label.trim().eq_ignore_ascii_case("wide_number_mode")
                    || !matches!(
                        mode.trim(),
                        "'round'" | "'exact'" | "\"round\"" | "\"exact\""
                    )
                {
                    return Err("invalid FLOAT option");
                }
                if mode.trim().contains("exact") {
                    "'exact'"
                } else {
                    "'round'"
                }
            } else {
                "'round'"
            };
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS JSON)"
            } else {
                value
            };
            format!("bq_internal.`json_float`({value}, {mode}, {safe})")
        }
        ("FLOAT64" | "DOUBLE", [value]) | ("FLOAT64" | "DOUBLE", [value, _]) => {
            let mode = if let Some(option) = args.get(1) {
                let (name, mode) = option.split_once("=>").ok_or("invalid FLOAT64 option")?;
                if !name.trim().eq_ignore_ascii_case("wide_number_mode") {
                    return Err("invalid FLOAT64 option");
                }
                mode.trim()
            } else {
                "'round'"
            };
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS JSON)"
            } else {
                value
            };
            let binding = names.get(false)?;
            format!(
                "list_extract(list_transform([{value}], lambda {binding}: CASE WHEN NOT main.`=`(typeof({binding}), 'JSON') THEN error('FLOAT64 requires JSON') WHEN {binding} IS NULL THEN NULL ELSE bq_json_float64(CAST({binding} AS VARCHAR), {mode}, {safe}) END), 1)"
            )
        }
        ("COVAR_POP" | "COVAR_SAMP" | "CORR", [a, b])
            if window
                && [a, b].iter().all(|v| {
                    !v.is_empty()
                        && v.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
                }) =>
        {
            let function = upper.to_ascii_lowercase();
            format!(
                "bq_window_{function}(bq_internal.`window_stat_pair_input`({a}, {b}), bq_internal.`window_stat_pair_input`({b}, {a}))"
            )
        }
        ("COVAR_POP" | "COVAR_SAMP", [a, b])
            if !window
                && [a, b].iter().all(|v| stat_aggregation::safe_operand(v))
                && !sql.to_ascii_uppercase().contains("PIVOT")
                && !offset_word(chars, end, false)
                    .is_some_and(|(word, _)| word.eq_ignore_ascii_case("FILTER")) =>
        {
            format!(
                "CAST(bq_internal.`{}_checked`({a}, {b}) AS DOUBLE)",
                upper.to_ascii_lowercase()
            )
        }
        ("COVAR_POP" | "COVAR_SAMP", [a, b]) => format!("{}({a}, {b})", upper.to_ascii_lowercase()),
        ("CORR", [a, b])
            if window
                && [a, b].iter().all(|v| {
                    !v.is_empty()
                        && v.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
                }) =>
        {
            let mut at = next + 4;
            while chars.get(at).is_some_and(|c| c.is_whitespace()) {
                at += 1;
            }
            let (spec, safe_spec) = if chars.get(at) == Some(&'(') {
                let (_, close) = function_args(chars, at)?;
                let body: String = chars[at + 1..close - 1].iter().collect();
                *i = close;
                let safe = safe_corr_inline_window(&body);
                (
                    format!("({})", rewrite_functions_nested(&body, depth + 1, names)?),
                    safe,
                )
            } else {
                let start = at;
                if chars.get(at) == Some(&'`') {
                    at = skip_quoted(chars, at).ok_or("unterminated window name")?;
                } else {
                    while chars
                        .get(at)
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
                    {
                        at += 1;
                    }
                }
                if at == start {
                    return Err("invalid window name");
                }
                *i = at;
                let name: String = chars[start..at].iter().collect();
                let safe = !sql.contains(['?', '@']) && safe_corr_named_window(sql, &name);
                (name, safe)
            };
            if safe_spec {
                format!(
                    "CASE WHEN COUNT(CASE WHEN {a} IS NOT NULL AND {b} IS NOT NULL THEN 1 END) OVER {spec} < 2 THEN NULL ELSE corr({a}, {b}) OVER {spec} END"
                )
            } else {
                *i = end;
                format!("corr({a}, {b})")
            }
        }
        ("CORR", [a, b])
            if [a, b].iter().all(|v| {
                v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
            }) && !sql.to_ascii_uppercase().contains("PIVOT")
                && !offset_word(chars, end, false)
                    .is_some_and(|(word, _)| word.eq_ignore_ascii_case("OVER")) =>
        {
            format!("CAST(bq_internal.`corr_checked`({a}, {b}) AS DOUBLE)")
        }
        ("CORR", [a, b]) => format!("corr({a}, {b})"),
        (
            "EUCLIDEAN_DISTANCE" | "COSINE_DISTANCE" | "DOT_PRODUCT" | "MANHATTAN_DISTANCE",
            [a, b],
        ) => {
            format!(
                "bq_internal.`{}{}`({a}, {b})",
                if safe { "safe_" } else { "" },
                upper.to_ascii_lowercase()
            )
        }
        (
            "VAR_POP" | "VAR_SAMP" | "VARIANCE" | "STDDEV" | "STDDEV_POP" | "STDDEV_SAMP",
            [value],
        ) if window => {
            let distinct = starts_distinct(value);
            let value = if distinct {
                value.trim_start()[8..].trim_start()
            } else {
                value
            };
            let qualifier = if distinct { "DISTINCT " } else { "" };
            let function = match upper {
                "VAR_POP" => "var_pop",
                "VAR_SAMP" | "VARIANCE" => "var_samp",
                "STDDEV_POP" => "stddev_pop",
                _ => "stddev_samp",
            };
            format!("bq_window_{function}({qualifier}bq_internal.`window_stat_input`({value}))")
        }
        (
            "VAR_POP" | "VAR_SAMP" | "VARIANCE" | "STDDEV" | "STDDEV_POP" | "STDDEV_SAMP",
            [value],
        ) if safe_stat_operand
            && !window
            && !sql.to_ascii_uppercase().contains("PIVOT")
            && !offset_word(chars, end, false)
                .is_some_and(|(word, _)| word.eq_ignore_ascii_case("FILTER")) =>
        {
            let population = matches!(upper, "VAR_POP" | "STDDEV_POP");
            let function = if population {
                "variance_pop_checked"
            } else {
                "variance_samp_checked"
            };
            let variance = format!("bq_internal.`{function}`({value})");
            if upper.starts_with("STDDEV") {
                let function = if population {
                    "stddev_pop_checked"
                } else {
                    "stddev_samp_checked"
                };
                format!("bq_internal.`{function}`({value})")
            } else {
                variance
            }
        }
        ("VAR_POP", [value])
            if !value
                .trim_start()
                .to_ascii_uppercase()
                .starts_with("DISTINCT ")
                && !sql.to_ascii_uppercase().contains("PIVOT")
                && !offset_word(chars, end, false)
                    .is_some_and(|(word, _)| word.eq_ignore_ascii_case("OVER")) =>
        {
            format!("CAST(bq_internal.`variance_pop`({value}) AS DOUBLE)")
        }
        ("VAR_POP", [value]) => format!("var_pop({value})"),
        ("VAR_SAMP" | "VARIANCE" | "STDDEV" | "STDDEV_POP" | "STDDEV_SAMP", [value]) => {
            format!("{upper}({value})")
        }
        ("NORMALIZE", [value, mode]) => {
            let mode = mode.trim();
            if !["NFC", "NFD", "NFKC", "NFKD"]
                .iter()
                .any(|m| mode.eq_ignore_ascii_case(m))
            {
                return Err("Invalid normalization mode");
            }
            format!("bq_normalize({value}, '{}')", mode.to_ascii_uppercase())
        }
        ("NORMALIZE_AND_CASEFOLD", [value, mode]) => {
            let mode = mode.trim();
            if !["NFC", "NFD", "NFKC", "NFKD"]
                .iter()
                .any(|m| mode.eq_ignore_ascii_case(m))
            {
                return Err("Invalid normalization mode");
            }
            format!(
                "bq_normalize_casefold({value}, '{}')",
                mode.to_ascii_uppercase()
            )
        }
        ("REPLACE", [value, pattern, replacement]) => {
            if let Some(collated) = functions::collated_affix("REPLACE", args) {
                collated?
            } else {
                format!("bq_replace({value}, {pattern}, {replacement})")
            }
        }
        (function @ ("STARTS_WITH" | "ENDS_WITH"), [value, pattern]) => {
            if let Some(collated) = functions::collated_affix(function, args) {
                collated?
            } else {
                format!("bq_{}({value}, {pattern})", function.to_ascii_lowercase())
            }
        }
        ("STRPOS", [value, pattern]) => {
            if let Some(collated) = functions::collated_affix("STRPOS", args) {
                collated?
            } else {
                format!("bq_instr({value}, {pattern}, 1, 1)")
            }
        }
        ("INITCAP", [value]) => {
            format!("bq_initcap({value}, ' \t\n\r[](){{}} /|\\\\<>!?@\"^#$&~_,.:;*%+-')")
        }
        ("INITCAP", [value, delimiters]) => {
            format!("bq_initcap({value}, {delimiters})")
        }
        ("EDIT_DISTANCE", [a, b, option]) => {
            let limit = if let Some((name, limit)) = option.split_once("=>") {
                if !name.trim().eq_ignore_ascii_case("max_distance") {
                    return Err("Invalid EDIT_DISTANCE option");
                }
                limit.trim()
            } else {
                option.as_str()
            };
            format!("bq_edit_distance({a}, {b}, CAST({limit} AS BIGINT))")
        }
        ("INSTR", _) => {
            if let Some(collated) = functions::collated_instr(args) {
                collated?
            } else {
                functions::Instr::parse(args)
                    .ok_or("Invalid INSTR arguments")?
                    .render()
            }
        }
        ("REGEXP_EXTRACT_ALL", [value, pattern]) => {
            format!("bq_internal.`regexp_extract_all`({value}, {pattern})")
        }
        ("REGEXP_EXTRACT" | "REGEXP_SUBSTR", [value, pattern]) => {
            regex_extract(value, pattern, "1", "1", safe)
        }
        ("REGEXP_EXTRACT" | "REGEXP_SUBSTR", [value, pattern, position]) => {
            regex_extract(value, pattern, position, "1", safe)
        }
        ("REGEXP_EXTRACT" | "REGEXP_SUBSTR", [value, pattern, position, occurrence]) => {
            regex_extract(value, pattern, position, occurrence, safe)
        }
        ("LOGICAL_AND", [value]) => format!("bool_and({value})"),
        ("LOGICAL_OR", [value]) => format!("bool_or({value})"),
        ("FORMAT", [_, ..]) => functions::grouped_format(args)
            .or_else(|| functions::dynamic_format(args))
            .or_else(|| functions::text_format(args))
            .unwrap_or_else(|| format!("printf({})", args.join(", "))),
        ("JSON_CONTAINS", [a, b]) => format!(
            "(SELECT CASE WHEN typeof(a) NOT IN ('JSON', '\"NULL\"') OR typeof(b) NOT IN ('JSON', '\"NULL\"') THEN error('JSON_CONTAINS requires JSON arguments') ELSE bq_json_contains(CAST(a AS VARCHAR), CAST(b AS VARCHAR)) END FROM (SELECT {a} AS a, {b} AS b))"
        ),
        ("SPLIT", [value]) => {
            let args = [value.clone(), "','".to_string()];
            if let Some(collated) = functions::collated_affix("SPLIT", &args) {
                collated?
            } else {
                format!("string_split({value}, ',')")
            }
        }
        ("SPLIT", [value, delimiter]) => {
            if let Some(collated) = functions::collated_affix("SPLIT", args) {
                collated?
            } else {
                let value = if value.trim().eq_ignore_ascii_case("NULL")
                    && delimiter.trim().eq_ignore_ascii_case("NULL")
                {
                    "CAST(NULL AS VARCHAR)"
                } else {
                    value
                };
                format!(
                    "(SELECT CASE WHEN __bq_split.v IS NULL OR __bq_split.d IS NULL THEN NULL ELSE bq_internal.`split_values`(__bq_split.v, __bq_split.d) END FROM (SELECT {value} AS v, {delimiter} AS d) AS __bq_split)"
                )
            }
        }
        ("REPEAT", [value, count]) => {
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS VARCHAR)"
            } else {
                value
            };
            format!(
                "(SELECT CASE WHEN __bq_repeat.v IS NULL OR __bq_repeat.n IS NULL THEN NULL WHEN __bq_repeat.n < 0 THEN error('repeat count cannot be negative') WHEN __bq_repeat.size = 0 THEN __bq_repeat.v WHEN __bq_repeat.n > 10485760 // greatest(__bq_repeat.size, 1) THEN error('repeat output too large') ELSE repeat(__bq_repeat.v, __bq_repeat.n) END FROM (SELECT v, n, CASE WHEN typeof(v) = 'BLOB' THEN octet_length(v::BLOB) ELSE strlen(v::VARCHAR) END AS size FROM (SELECT {value} AS v, {count} AS n)) AS __bq_repeat)"
            )
        }
        ("CONCAT", [value]) => concat_argument(value),
        ("CONCAT", [_, _, ..]) => {
            if args
                .iter()
                .any(|value| value.trim().eq_ignore_ascii_case("NULL"))
            {
                let exemplar = args
                    .iter()
                    .position(|value| !value.trim().eq_ignore_ascii_case("NULL"));
                let null = exemplar.map_or_else(
                    || "CAST(NULL AS VARCHAR)".into(),
                    |index| {
                        format!(
                            "cast_to_type(NULL, bq_internal.`concat_one`(__bq_concat.c{index}))"
                        )
                    },
                );
                let fields: Vec<_> = args
                    .iter()
                    .enumerate()
                    .map(|(index, value)| format!("c{index} := ({value})"))
                    .collect();
                let values: Vec<_> = args
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        if value.trim().eq_ignore_ascii_case("NULL") {
                            null.clone()
                        } else {
                            concat_argument(&format!("__bq_concat.c{index}"))
                        }
                    })
                    .collect();
                format!(
                    "list_extract(list_transform([struct_pack({})], lambda __bq_concat: (({}))), 1)",
                    fields.join(", "),
                    values.join(") || (")
                )
            } else {
                let args: Vec<_> = args.iter().map(|arg| concat_argument(arg)).collect();
                format!("(({}))", args.join(") || ("))
            }
        }
        ("ELEMENTWISE_SUM" | "ELEMENTWISE_AVG", [value]) => {
            let function = if upper == "ELEMENTWISE_SUM" {
                "elementwise_sum"
            } else {
                "elementwise_avg"
            };
            let distinct = starts_distinct(value);
            let value = if distinct {
                value.trim_start()[8..].trim_start()
            } else {
                value.as_str()
            };
            if let Some((array, having)) = clause(value, "HAVING") {
                if window {
                    return Err("HAVING is not supported in a window aggregate");
                }
                let (kind, key) = having
                    .trim()
                    .split_once(char::is_whitespace)
                    .ok_or("invalid aggregate HAVING")?;
                let maximum = if kind.eq_ignore_ascii_case("MAX") {
                    true
                } else if kind.eq_ignore_ascii_case("MIN") {
                    false
                } else {
                    return Err("invalid aggregate HAVING");
                };
                let suffix = if distinct {
                    "_having_distinct"
                } else {
                    "_having"
                };
                format!(
                    "bq_internal.`{function}{suffix}`({array}, {}, {maximum})",
                    key.trim()
                )
            } else if window {
                let mut open = next + 4;
                while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                    open += 1;
                }
                if chars.get(open) != Some(&'(') {
                    return Err("unsupported named window");
                }
                let (_, close) = function_args(chars, open)?;
                let spec: String = chars[open + 1..close - 1].iter().collect();
                let spec = rewrite_functions_nested(&spec, depth + 1, names)?;
                *i = close;
                let distinct = if distinct { "DISTINCT " } else { "" };
                format!(
                    "bq_internal.`{function}_window`(cast_to_type(NULL, {value}), list({distinct}{value}) OVER ({spec}))"
                )
            } else if distinct {
                format!("bq_internal.`{function}_distinct`({value})")
            } else {
                format!("bq_internal.`{function}`({value})")
            }
        }
        ("ARRAY_ZIP", _) => array_zip::render(args, safe)?,
        ("ADD_MONTHS" | "NEXT_DAY", [value, arg]) => {
            let value = temporal_literal(value, "DATE");
            format!(
                "bq_internal.`{}`({value}, {arg})",
                upper.to_ascii_lowercase()
            )
        }
        ("MONTHS_BETWEEN", [left, right]) => {
            let left = temporal_literal(left, "DATETIME");
            let right = temporal_literal(right, "DATETIME");
            format!("bq_internal.`months_between`({left}, {right})")
        }
        (
            "BIT_CAST_TO_BYTES" | "BIT_CAST_TO_INT32" | "BIT_CAST_TO_UINT32" | "BIT_CAST_TO_INT64"
            | "BIT_CAST_TO_UINT64" | "BIT_CAST_TO_FLOAT" | "BIT_CAST_TO_DOUBLE",
            [value],
        ) => {
            format!("bq_{}({value})", upper.to_ascii_lowercase())
        }
        ("ENCODE_VECTOR", [array]) => {
            format!("bq_internal.`encode_vector`({array}, NULL, 'FLOAT32', {safe})")
        }
        ("ENCODE_VECTOR", [array, dims]) => {
            format!("bq_internal.`encode_vector`({array}, {dims}, 'FLOAT32', {safe})")
        }
        ("ENCODE_VECTOR", [array, dims, encoding]) => {
            format!("bq_internal.`encode_vector`({array}, {dims}, {encoding}, {safe})")
        }
        ("DECODE_VECTOR" | "VECTOR_DIMENSION_COUNT" | "VECTOR_ENCODING", [value]) => {
            format!("bq_internal.`{}`({value})", upper.to_ascii_lowercase())
        }
        ("L1_NORM" | "L2_NORM", [value]) => format!(
            "bq_internal.`vector_{}`({value})",
            upper.to_ascii_lowercase()
        ),
        ("MAP_FROM_ARRAY", [arg]) => {
            let safe_call = safe;
            safe = false;
            format!("bq_internal.`map_from_array`({arg}, {safe_call})")
        }
        (
            "MAP_CARDINALITY"
            | "MAP_EMPTY"
            | "MAP_ENTRIES_SORTED"
            | "MAP_ENTRIES_UNSORTED"
            | "MAP_KEYS_SORTED"
            | "MAP_KEYS_UNSORTED"
            | "MAP_VALUES_SORTED"
            | "MAP_VALUES_UNSORTED"
            | "MAP_VALUES_SORTED_BY_KEY",
            [arg],
        ) => {
            format!("bq_internal.`{}`({arg})", upper.to_ascii_lowercase())
        }
        ("MAP_GET" | "MAP_CONTAINS_KEY", [map, key]) => {
            safe = false;
            format!("bq_internal.`{}`({map}, {key})", upper.to_ascii_lowercase())
        }
        ("MAP_GET", [map, key, default]) => {
            safe = false;
            format!("bq_internal.`map_get_default`({map}, {key}, {default})")
        }
        ("MAP_REPLACE", [map, keys @ ..])
            if keys.len() >= 2 && keys.last().is_some_and(|x| x.contains("->")) =>
        {
            let (parameter, body) = keys
                .last()
                .unwrap()
                .split_once("->")
                .ok_or("invalid MAP_REPLACE lambda")?;
            let parameter = parameter
                .trim()
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .unwrap_or(parameter.trim());
            if !valid_struct_alias(parameter)
                || parameter.to_ascii_lowercase().starts_with("__bq_map_")
            {
                return Err("invalid MAP_REPLACE lambda");
            }
            let keys = keys[..keys.len() - 1].join(", ");
            let value = format!(
                "list_extract(list_transform([__bq_map_entry.value], lambda {parameter}: list_extract(list_transform([({body})], lambda __bq_map_result: CASE WHEN can_cast_implicitly(__bq_map_result, __bq_map_entry.value) THEN cast_to_type(__bq_map_result, __bq_map_entry.value) ELSE error('invalid MAP_REPLACE value type') END), 1)), 1)"
            );
            let changed = format!(
                "struct_pack(__bq_map := list_transform(__bq_map_input.m.__bq_map, lambda __bq_map_entry: CASE WHEN len(list_filter(__bq_map_input.keys, lambda __bq_map_key: __bq_map_key IS NOT DISTINCT FROM __bq_map_entry.key)) > 0 THEN struct_pack(key := __bq_map_entry.key, value := {value}) ELSE __bq_map_entry END))"
            );
            let (changed, duplicate, missing) = if safe {
                safe = false;
                (format!("TRY({changed})"), "NULL", "NULL")
            } else {
                (
                    changed,
                    "error('Duplicate map key argument')",
                    "error('Map key does not exist')",
                )
            };
            format!(
                "list_extract(list_transform([struct_pack(m := {map}, keys := [{keys}])], lambda __bq_map_input: CASE WHEN __bq_map_input.m IS NULL THEN NULL WHEN len(list_distinct(list_transform(__bq_map_input.keys, lambda __bq_map_key: struct_pack(k := __bq_map_key)))) <> len(__bq_map_input.keys) THEN {duplicate} WHEN len(list_filter(__bq_map_input.keys, lambda __bq_map_key: len(bq_internal.`map_matches`(__bq_map_input.m, __bq_map_key)) = 0)) > 0 THEN {missing} ELSE {changed} END), 1)"
            )
        }
        ("MAP_INSERT" | "MAP_INSERT_OR_REPLACE" | "MAP_REPLACE", [map, pairs @ ..])
            if !pairs.is_empty() && pairs.len() % 2 == 0 =>
        {
            let entries = pairs
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| format!("struct_pack(key := ({}), value := ({}))", p[0], p[1]))
                .collect::<Vec<_>>()
                .join(", ");
            let mode = match upper {
                "MAP_INSERT" => 0,
                "MAP_REPLACE" => 1,
                _ => 2,
            };
            let safe_call = safe;
            safe = false;
            format!("bq_internal.`map_modify`({map}, [{entries}], {mode}, {safe_call})")
        }
        ("MAP_DELETE", [map, keys @ ..]) if !keys.is_empty() => {
            safe = false;
            format!("bq_internal.`map_delete`({map}, [{}])", keys.join(", "))
        }
        ("MAP_FILTER", [map, lambda]) => {
            let (parameters, body) = lambda
                .split_once("->")
                .ok_or("MAP_FILTER requires a lambda")?;
            let parameters = parameters
                .trim()
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .ok_or("invalid MAP_FILTER lambda")?;
            let parameters: Vec<_> = parameters.split(',').map(str::trim).collect();
            if parameters.len() != 2
                || parameters.iter().any(|p| {
                    !valid_struct_alias(p) || p.to_ascii_lowercase().starts_with("__bq_map_")
                })
                || parameters[0].eq_ignore_ascii_case(parameters[1])
            {
                return Err("invalid MAP_FILTER lambda");
            }
            let filtered = format!(
                "struct_pack(__bq_map := list_filter(__bq_map_input.__bq_map, lambda __bq_map_entry: list_extract(list_transform([__bq_map_entry.key], lambda {}: list_extract(list_transform([__bq_map_entry.value], lambda {}: ({body})), 1)), 1)))",
                parameters[0], parameters[1]
            );
            let filtered = if safe {
                safe = false;
                format!("TRY({filtered})")
            } else {
                filtered
            };
            format!(
                "list_extract(list_transform([{map}], lambda __bq_map_input: CASE WHEN __bq_map_input IS NULL THEN NULL ELSE {filtered} END), 1)"
            )
        }
        ("RANGE_INTERSECT", [a, b]) => {
            format!("bq_internal.`range_intersect`({a}, {b}, {safe})")
        }
        ("JUSTIFY_HOURS" | "JUSTIFY_DAYS" | "JUSTIFY_INTERVAL", [arg]) => {
            format!(
                "list_extract(list_transform([{arg}], lambda bq_i: CAST(bq_{}(date_part('year', bq_i) * 12 + date_part('month', bq_i), date_part('day', bq_i), date_part('hour', bq_i) * 3600000000 + date_part('minute', bq_i) * 60000000 + date_part('microsecond', bq_i)) AS INTERVAL)), 1)",
                upper.to_ascii_lowercase()
            )
        }
        ("MAKE_INTERVAL", _) => {
            let names = ["year", "month", "day", "hour", "minute", "second"];
            let funcs = [
                "to_years",
                "to_months",
                "to_days",
                "to_hours",
                "to_minutes",
                "to_seconds",
            ];
            let mut values: [Option<&str>; 6] = [None; 6];
            let mut positional = 0;
            let mut named = false;
            for arg in args {
                let (index, value) = if let Some((name, value)) = arg.split_once("=>") {
                    named = true;
                    (
                        names
                            .iter()
                            .position(|candidate| candidate.eq_ignore_ascii_case(name.trim()))
                            .ok_or("invalid MAKE_INTERVAL argument")?,
                        value.trim(),
                    )
                } else {
                    if named || positional >= values.len() {
                        return Err("invalid MAKE_INTERVAL argument order");
                    }
                    let index = positional;
                    positional += 1;
                    (index, arg.trim())
                };
                if value.is_empty() || values[index].replace(value).is_some() {
                    return Err("duplicate or empty MAKE_INTERVAL argument");
                }
            }
            let mut result = "INTERVAL '0' SECOND".to_string();
            for (index, value) in values.into_iter().enumerate() {
                if let Some(value) = value {
                    result = format!("main.`+`({result}, {}({value}))", funcs[index]);
                }
            }
            format!("bq_internal.`checked_interval`({result})")
        }
        ("APPLY", [value, lambda]) => {
            let (parameter, body) = lambda.split_once("->").ok_or("APPLY requires a lambda")?;
            let parameter = parameter.trim();
            if !valid_struct_alias(parameter) || body.trim().is_empty() {
                return Err("invalid APPLY lambda");
            }
            let body = comparisons::rewrite(body.trim().to_string())?;
            let body = if safe { format!("TRY({body})") } else { body };
            safe = false;
            format!("list_extract(list_transform([{value}], lambda {parameter}: {body}), 1)")
        }
        ("ARRAY_FILTER", [array, lambda]) => {
            if let Some(result) = array_search::indexed_lambda(array, lambda, true)? {
                result
            } else {
                array_search::render("ARRAY_FIND_ALL", args, false)?
            }
        }
        ("ARRAY_TRANSFORM", [array, lambda]) => {
            if let Some(result) = array_search::indexed_lambda(array, lambda, false)? {
                result
            } else {
                let (variable, expression) = lambda
                    .split_once("->")
                    .ok_or("expected array transform lambda")?;
                let variable = variable.trim();
                if variable.is_empty()
                    || !variable
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    || !variable
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    return Err("unsupported array transform lambda");
                }
                let expression = if expression.trim().eq_ignore_ascii_case("NULL") {
                    "CAST(NULL AS BIGINT)"
                } else {
                    expression
                };
                format!("list_transform({array}, lambda {variable}: {expression})")
            }
        }
        ("WITH", items) if items.len() >= 2 => {
            let mut result = items.last().ok_or("invalid WITH expression")?.clone();
            let mut bound = Vec::new();
            for item in &items[..items.len() - 1] {
                let (name, value) = clause(item, "AS").ok_or("missing WITH AS")?;
                let name = name.trim();
                if name.is_empty()
                    || !name
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    || value.is_empty()
                    || bound
                        .iter()
                        .any(|(existing, _): &(&str, &str)| name.eq_ignore_ascii_case(existing))
                {
                    return Err("invalid WITH binding");
                }
                bound.push((name, value));
            }
            for (name, value) in bound.into_iter().rev() {
                result =
                    format!("list_extract(list_transform([{value}], lambda {name}: {result}), 1)");
            }
            result
        }
        ("IFERROR", [value, fallback]) => {
            safe = false;
            let value = handler_scope::inline_scalar(value).unwrap_or_else(|| value.clone());
            if clause(out, "HAVING").is_some()
                && clause(out, "QUALIFY").is_none()
                && clause(out, "ORDER BY").is_none()
            {
                format!(
                    "(SELECT CASE WHEN __bq_try_result IS NULL THEN {fallback} ELSE __bq_try_result.value END FROM (SELECT TRY(struct_pack(value := {value})) AS __bq_try_result))"
                )
            } else {
                format!(
                    "list_extract(list_transform([TRY(struct_pack(value := {value}))], lambda __bq_try_result: CASE WHEN __bq_try_result IS NULL THEN {fallback} ELSE __bq_try_result.value END), 1)"
                )
            }
        }
        ("ISERROR", [value]) => {
            let value = handler_scope::inline_scalar(value).unwrap_or_else(|| value.clone());
            if clause(out, "HAVING").is_some()
                && clause(out, "QUALIFY").is_none()
                && clause(out, "ORDER BY").is_none()
            {
                format!(
                    "(SELECT __bq_try_result IS NULL FROM (SELECT TRY(struct_pack(value := {value})) AS __bq_try_result))"
                )
            } else {
                format!("(TRY(struct_pack(value := {value})) IS NULL)")
            }
        }
        ("NULLIFERROR", [value]) => {
            let value = handler_scope::inline_scalar(value).unwrap_or_else(|| value.clone());
            if clause(out, "HAVING").is_some()
                && clause(out, "QUALIFY").is_none()
                && clause(out, "ORDER BY").is_none()
            {
                format!("(SELECT TRY({value}))")
            } else {
                format!("TRY({value})")
            }
        }
        ("NULLIF", [left, right]) => format!(
            "list_extract(list_transform([struct_pack(a := {left}, b := {right})], lambda v: CASE WHEN bq_internal.`eq`(v.a, v.b) THEN NULL ELSE v.a END), 1)"
        ),
        ("ARRAY_INCLUDES", [_, target])
            if target.split_once("->").is_some_and(|(name, _)| {
                let name = name.trim();
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            }) =>
        {
            let selected = array_search::render("ARRAY_FIND_ALL", args, true)?;
            format!("(len({selected}) > 0)")
        }
        ("ARRAY_INCLUDES", [array, target]) => {
            if functions::unwrap_collation(target).is_some()
                || quantified::collated_like_source("NULL", array, true)?.is_some()
            {
                let selected = array_search::render("ARRAY_FIND_ALL", args, true)?;
                format!("(len({selected}) > 0)")
            } else {
                format!("list_contains({array}, {target})")
            }
        }
        ("ARRAY_INCLUDES_ANY" | "ARRAY_INCLUDES_ALL", [array, target]) => {
            let left = quantified::collated_like_source("NULL", array, true)?;
            let right = quantified::collated_like_source("NULL", target, true)?;
            let (array, target) = match (left, right) {
                (None, None) => (array.clone(), target.clone()),
                (left, right) => {
                    let spec = left
                        .as_ref()
                        .map(|v| &v.2)
                        .or_else(|| right.as_ref().map(|v| &v.2))
                        .unwrap();
                    if left.as_ref().zip(right.as_ref()).is_some_and(|(a, b)| {
                        !a.2.trim()
                            .trim_matches(['\'', '"'])
                            .eq_ignore_ascii_case(b.2.trim().trim_matches(['\'', '"']))
                    }) {
                        return Err("Conflicting collations");
                    }
                    let a = left.as_ref().map_or(array.as_str(), |v| v.1.as_str());
                    let b = right.as_ref().map_or(target.as_str(), |v| v.1.as_str());
                    (
                        format!(
                            "list_transform({a}, lambda __bq_collated_item: bq_collation_key(__bq_collated_item, {spec}))"
                        ),
                        format!(
                            "list_transform({b}, lambda __bq_collated_item: bq_collation_key(__bq_collated_item, {spec}))"
                        ),
                    )
                }
            };
            let condition = if upper == "ARRAY_INCLUDES_ANY" {
                "len(list_filter(__bq_targets, lambda __bq_element: coalesce(list_contains(__bq_array, __bq_element), false))) > 0"
            } else {
                "len(list_filter(__bq_targets, lambda __bq_element: NOT coalesce(list_contains(__bq_array, __bq_element), false))) = 0"
            };
            format!(
                "(SELECT CASE WHEN __bq_array IS NULL OR __bq_targets IS NULL THEN NULL ELSE {condition} END FROM (SELECT {array} AS __bq_array, {target} AS __bq_targets))"
            )
        }
        ("RANGE_START" | "RANGE_END", [value]) if value.trim().eq_ignore_ascii_case("NULL") => {
            "CAST(NULL AS BIGINT)".into()
        }
        (name @ ("RANGE_START" | "RANGE_END"), [value]) => format!("{name}({value})"),
        (
            "DATE_BUCKET" | "DATETIME_BUCKET" | "TIMESTAMP_BUCKET",
            [value, width] | [value, width, _],
        ) => {
            let target = match upper {
                "DATE_BUCKET" => "DATE",
                "DATETIME_BUCKET" => "DATETIME",
                _ => "TIMESTAMPTZ",
            };
            let value = temporal_literal(value, target);
            let width = if width.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS INTERVAL)".to_string()
            } else {
                width.clone()
            };
            let origin = args
                .get(2)
                .map(|v| format!(", {}", temporal_literal(v, target)))
                .unwrap_or_default();
            format!("{}({value}, {width}{origin})", upper)
        }
        ("ARRAY_REDUCE", _) => array_reduce::render(args, names)?,
        ("ARRAY_DISTINCT", [value]) => {
            let collated = quantified::collated_like_source("NULL", value, true)?;
            let source = collated.as_ref().map_or(value.as_str(), |v| v.1.as_str());
            let source = if source.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS BIGINT[])"
            } else {
                source
            };
            let array = names.get(false)?;
            let item = format!("{array}_item");
            let ordinal = format!("{array}_ordinal");
            let group = format!("{array}_group");
            let position = format!("{array}_position");
            let key = collated.as_ref().map_or_else(
                || item.clone(),
                |v| format!("bq_collation_key({item}, {})", v.2),
            );
            format!(
                "(SELECT CASE WHEN {array} IS NULL THEN NULL ELSE COALESCE((SELECT list({group} ORDER BY {position}) FROM (SELECT first({item} ORDER BY {ordinal}) AS {group}, min({ordinal}) AS {position} FROM UNNEST({array}) WITH ORDINALITY AS __bq_distinct_items({item}, {ordinal}) GROUP BY {key})), list_slice({array}, 1, 0)) END FROM (SELECT {source} AS {array}))"
            )
        }
        ("ARRAY_IS_DISTINCT", [value]) => {
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS BIGINT[])"
            } else {
                value.as_str()
            };
            format!(
                "(SELECT CASE WHEN a IS NULL THEN NULL ELSE len(list_distinct(a)) + CASE WHEN list_count(a) < len(a) THEN 1 ELSE 0 END = len(a) END FROM (SELECT {value} AS a))"
            )
        }
        ("ARRAY_FIND" | "ARRAY_FIND_ALL" | "ARRAY_OFFSET" | "ARRAY_OFFSETS", _) => {
            array_search::render(upper, args, false)?
        }
        ("ARRAY_FIRST_N", [value, count]) => {
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS BIGINT[])"
            } else {
                value.as_str()
            };
            let negative = if safe {
                "NULL"
            } else {
                "error('ARRAY_FIRST_N count must not be negative')"
            };
            format!(
                "(SELECT CASE WHEN a IS NULL OR n IS NULL THEN NULL WHEN typeof(n) NOT IN ('TINYINT', 'SMALLINT', 'INTEGER', 'BIGINT', 'UTINYINT', 'USMALLINT', 'UINTEGER', 'UBIGINT') THEN error('invalid ARRAY_FIRST_N count') WHEN n < 0 THEN {negative} WHEN n >= len(a) THEN a ELSE list_slice(a, 1, CAST(n AS BIGINT)) END FROM (SELECT {value} AS a, {count} AS n))"
            )
        }
        ("ARRAY_FIRST" | "ARRAY_LAST", [value]) => {
            let index = if upper == "ARRAY_FIRST" { 1 } else { -1 };
            let empty = if safe {
                "NULL"
            } else if upper == "ARRAY_FIRST" {
                "error('ARRAY_FIRST cannot get the first element of an empty array')"
            } else {
                "error('ARRAY_LAST cannot get the last element of an empty array')"
            };
            format!(
                "(SELECT CASE WHEN bq_array IS NULL THEN NULL WHEN len(bq_array) = 0 THEN {empty} ELSE list_extract(bq_array, {index}) END FROM (SELECT {value} AS bq_array))"
            )
        }
        ("ARRAY_CONCAT", [_, _, ..]) => format!("(({}))", args.join(") || (")),
        ("ARRAY_TO_STRING", [values, delimiter]) => {
            format!("array_to_string({values}, {delimiter})")
        }
        ("ARRAY_TO_STRING", [values, delimiter, null_text]) => {
            format!(
                "array_to_string(list_transform({values}, lambda item: coalesce(item, {null_text})), {delimiter})"
            )
        }
        ("GREATEST" | "LEAST", [first, rest @ ..]) => {
            let function = upper.to_ascii_lowercase();
            let mut value = first.clone();
            for arg in rest {
                value = format!(
                    "list_extract(list_transform([struct_pack(a:=({value}),b:=({arg}))], lambda v: bq_internal.`{function}_value`(v.a,v.b)),1)"
                );
            }
            value
        }
        ("FORMAT_DATE" | "FORMAT_DATETIME", [fmt, value]) => {
            let zone = time_zone::sql().unwrap_or_else(|| "'UTC'".into());
            let value = format!("bq_internal.`local_civil`({value}, {zone})");
            let binding = names.get(false)?;
            let formatted = civil_format(&binding, fmt);
            format!("list_extract(list_transform([({value})], lambda {binding}: {formatted}), 1)")
        }
        ("FORMAT_DATETIME", [fmt, value, zone]) => {
            let binding = names.get(false)?;
            let local = names.get(true)?;
            let formatted = civil_format(&local, fmt);
            format!(
                "list_extract(list_transform([({value})], lambda {binding}: CASE WHEN {binding} IS NULL THEN NULL WHEN typeof({binding}) = 'TIMESTAMP WITH TIME ZONE' THEN list_extract(list_transform([make_timestamp(bq_timezone_local(epoch_us(TRY_CAST({binding} AS TIMESTAMPTZ)), {zone}))], lambda {local}: {formatted}), 1) ELSE error('FORMAT_DATETIME requires TIMESTAMP') END), 1)"
            )
        }
        ("FORMAT_TIME", [fmt, value]) => format!(
            "strftime(DATE '1970-01-01' + CAST({value} AS TIME), bq_temporal_format({fmt}))"
        ),
        ("DATE_DIFF" | "DATETIME_DIFF", [end, start, part]) => {
            if let Some(offset) = week_offset(part) {
                let start = week_start(start, offset);
                let end = week_start(end, offset);
                format!("(date_diff('day', {start}, {end}) // 7)")
            } else {
                let part = date_part(part)?;
                let divisor = match part.to_ascii_uppercase().as_str() {
                    "MICROSECOND" => 1_i64,
                    "MILLISECOND" => 1_000,
                    "SECOND" => 1_000_000,
                    "MINUTE" => 60_000_000,
                    "HOUR" => 3_600_000_000,
                    "DAY" => 86_400_000_000,
                    _ => 0,
                };
                let timestamp_diff = if divisor == 0 {
                    "error('unsupported TIMESTAMP_DIFF part')".into()
                } else {
                    format!(
                        "((epoch_us(TRY_CAST(v.e AS TIMESTAMPTZ)) - epoch_us(TRY_CAST(v.s AS TIMESTAMPTZ))) // {divisor})"
                    )
                };
                format!(
                    "list_extract(list_transform([struct_pack(e := {end}, s := {start})], lambda v: CASE WHEN typeof(v.e) = 'TIMESTAMP WITH TIME ZONE' AND typeof(v.s) = 'TIMESTAMP WITH TIME ZONE' THEN {timestamp_diff} ELSE date_diff('{part}', bq_internal.`utc_civil`(v.s), bq_internal.`utc_civil`(v.e)) END), 1)"
                )
            }
        }
        ("TIME_DIFF", [end, start, part]) => {
            let part = match part.trim().to_ascii_uppercase().as_str() {
                "MICROSECOND" => "microsecond",
                "MILLISECOND" => "millisecond",
                "SECOND" => "second",
                "MINUTE" => "minute",
                "HOUR" => "hour",
                _ => return Err("unsupported TIME_DIFF part"),
            };
            format!("date_diff('{part}', {start}, {end})")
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
        (function @ ("DATE_ADD" | "DATE_SUB"), [date, interval]) => {
            let date = if date.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS DATE)"
            } else {
                date.as_str()
            };
            let operation = if function.ends_with("_ADD") {
                "add"
            } else {
                "sub"
            };
            format!("bq_internal.`temporal_{operation}`({date}, {interval})")
        }
        (function @ ("DATETIME_ADD" | "DATETIME_SUB"), [value, interval]) => {
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS DATETIME)"
            } else {
                value.as_str()
            };
            let operation = if function.ends_with("_ADD") {
                "add"
            } else {
                "sub"
            };
            format!(
                "bq_internal.`temporal_{operation}`(bq_internal.`datetime_input`({value}), {interval})"
            )
        }
        (
            function @ ("TIME_ADD" | "TIME_SUB" | "TIMESTAMP_ADD" | "TIMESTAMP_SUB"),
            [value, interval],
        ) => {
            let op = if function.ends_with("_ADD") { "+" } else { "-" };
            let typ = function.split('_').next().unwrap();
            let literal: Vec<char> = value.trim().chars().collect();
            let value = if typ == "TIMESTAMP"
                && literal.first() == Some(&'\'')
                && skip_quoted(&literal, 0) == Some(literal.len())
            {
                timestamp_from_micros(&format!(
                    "bq_parse_timestamp_zone({value}, {})",
                    time_zone::sql().as_deref().unwrap_or("'UTC'")
                ))
            } else {
                value.clone()
            };
            let typ = if typ == "TIMESTAMP" {
                "TIMESTAMPTZ"
            } else {
                typ
            };
            format!("CAST(({value} {op} {interval}) AS {typ})")
        }
        ("GENERATE_DATE_ARRAY", [start, end]) | ("GENERATE_DATE_ARRAY", [start, end, _]) => {
            let date = |value: &str| {
                let value = value.trim();
                let chars: Vec<_> = value.chars().collect();
                if chars.first() == Some(&'\'') && skip_quoted(&chars, 0) == Some(chars.len()) {
                    format!("CAST({value} AS DATE)")
                } else {
                    value.to_string()
                }
            };
            let start = date(start);
            let end = date(end);
            let step = args.get(2).map_or("INTERVAL 1 DAY", String::as_str);
            let interval = names.get(false)?;
            format!(
                "list_extract(list_transform([({step})], lambda {interval}: CASE WHEN {interval} = INTERVAL 0 DAY THEN error('Sequence step cannot be 0') ELSE list_transform(generate_series({start}, {end}, {interval}), lambda x: CAST(x AS DATE)) END), 1)"
            )
        }
        ("GENERATE_TIMESTAMP_ARRAY", [start, end, step]) => {
            let timestamp = |value: &str| {
                let value = value.trim();
                let chars: Vec<_> = value.chars().collect();
                if value.eq_ignore_ascii_case("NULL") {
                    "CAST(NULL AS TIMESTAMPTZ)".into()
                } else if chars.first() == Some(&'\'')
                    && skip_quoted(&chars, 0) == Some(chars.len())
                {
                    timestamp_from_micros(&format!("bq_parse_timestamp({value})"))
                } else {
                    value.to_string()
                }
            };
            let start = timestamp(start);
            let end = timestamp(end);
            let interval = names.get(false)?;
            format!(
                "list_extract(list_transform([({step})], lambda {interval}: CASE WHEN {interval} = INTERVAL 0 DAY THEN error('Sequence step cannot be 0') ELSE list_transform(generate_series(make_timestamp(epoch_us({start})), make_timestamp(epoch_us({end})), {interval}), lambda x: {}) END), 1)",
                timestamp_from_micros("epoch_us(x)")
            )
        }
        (function @ ("DATETIME_TRUNC" | "TIME_TRUNC"), [value, part]) => {
            if function == "TIME_TRUNC" {
                let part = date_part(part)?;
                format!(
                    "CAST(date_trunc('{part}', DATE '1970-01-01' + CAST({value} AS TIME)) AS TIME)"
                )
            } else {
                let value = if value.trim().eq_ignore_ascii_case("NULL") {
                    "CAST(NULL AS DATETIME)"
                } else {
                    value.as_str()
                };
                temporal_trunc(&format!("bq_internal.`datetime_input`({value})"), part)?
            }
        }
        ("TIMESTAMP_TRUNC", [value, part]) => {
            timestamp_trunc(value, part, time_zone::sql().as_deref().unwrap_or("'UTC'"))?
        }
        ("TIMESTAMP_TRUNC", [value, part, zone]) => timestamp_trunc(value, part, zone)?,
        ("DATE_TRUNC", [date, part]) => {
            let value = if date.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS DATE)".into()
            } else if date.trim().starts_with('\'') {
                format!("CAST({date} AS DATE)")
            } else {
                date.clone()
            };
            temporal_trunc(&value, part)?
        }
        ("UNIX_SECONDS", [value]) => {
            let micros = names.get(true)?;
            format!(
                "list_extract(list_transform([epoch_us({value})], lambda {micros}: ({micros} // 1000000) + (({micros} % 1000000 + 1000000) // 1000000) - 1), 1)"
            )
        }
        ("APPROX_QUANTILES", [value, n]) => {
            let (n, respect) = if let Some((n, _)) = clause(n, "RESPECT NULLS") {
                (n, true)
            } else if let Some((n, _)) = clause(n, "IGNORE NULLS") {
                (n, false)
            } else {
                (n.as_str(), false)
            };
            let (distinct, value) = if value
                .get(..9)
                .is_some_and(|p| p.eq_ignore_ascii_case("DISTINCT "))
            {
                ("DISTINCT ", value[9..].trim())
            } else {
                ("", value.as_str())
            };
            let filter = if respect {
                "".to_string()
            } else {
                format!(" FILTER (WHERE {value} IS NOT NULL)")
            };
            format!(
                "bq_internal.`approx_quantiles`(list({distinct}{value} ORDER BY {value} NULLS FIRST){filter}, {n})"
            )
        }
        ("APPROX_TOP_SUM", [value, weight, n]) => {
            let invalid = format!(
                "WHEN {n} IS NULL THEN error('The second argument to APPROX_TOP_SUM function must not be NULL') WHEN {n} <= 0 THEN error('The second argument to APPROX_TOP_SUM function must be positive') WHEN {n} > 100000 THEN error('The second argument to APPROX_TOP_SUM function cannot be greater than 100000')"
            );
            let chars: Vec<_> = value.chars().collect();
            let numeric = value
                .trim_start_matches('-')
                .trim()
                .strip_prefix("CAST(")
                .and_then(|s| {
                    s.strip_suffix(" AS BIGINT)")
                        .or_else(|| s.strip_suffix(" AS DOUBLE)"))
                })
                .is_some_and(|s| s.parse::<f64>().is_ok());
            let constant = numeric
                || value.eq_ignore_ascii_case("TRUE")
                || value.eq_ignore_ascii_case("FALSE")
                || value.eq_ignore_ascii_case("NULL")
                || value == "?"
                || (value.starts_with('@')
                    && value[1..]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_'))
                || (value.starts_with('\'') && skip_quoted(&chars, 0) == Some(chars.len()));
            if constant {
                format!(
                    "(CASE {invalid} WHEN count(*) = 0 THEN NULL ELSE [struct_pack(value := first({value}), sum := bq_internal.`big_sum`(bq_internal.`top_weight`({weight})))] END)"
                )
            } else {
                format!(
                    "(CASE {invalid} ELSE (SELECT list(struct_pack(value := v, sum := total) ORDER BY CAST(bq_big_scaled((TRY_CAST(total AS STRUCT(__bq_bignumeric VARCHAR))).__bq_bignumeric) AS BIGNUM) DESC NULLS LAST, CASE WHEN starts_with(typeof(total), 'DECIMAL') OR typeof(total) IN ('BIGINT', 'INTEGER', 'SMALLINT', 'TINYINT') THEN TRY_CAST(total AS DECIMAL(38,9)) END DESC NULLS LAST, TRY_CAST(total AS DOUBLE) DESC NULLS LAST) FROM (SELECT p.v AS v, bq_internal.`big_sum`(p.w) AS total FROM UNNEST(list(struct_pack(v := {value}, w := bq_internal.`top_weight`({weight})))) AS t(p) GROUP BY p.v ORDER BY CAST(bq_big_scaled((TRY_CAST(total AS STRUCT(__bq_bignumeric VARCHAR))).__bq_bignumeric) AS BIGNUM) DESC NULLS LAST, CASE WHEN starts_with(typeof(total), 'DECIMAL') OR typeof(total) IN ('BIGINT', 'INTEGER', 'SMALLINT', 'TINYINT') THEN TRY_CAST(total AS DECIMAL(38,9)) END DESC NULLS LAST, TRY_CAST(total AS DOUBLE) DESC NULLS LAST LIMIT {n})) END)"
                )
            }
        }
        ("APPROX_TOP_COUNT", [value, n]) => format!(
            "(CASE WHEN {n} IS NULL THEN error('The second argument to APPROX_TOP_COUNT function must not be NULL') WHEN {n} <= 0 THEN error('The second argument to APPROX_TOP_COUNT function must be positive') WHEN {n} > 100000 THEN error('The second argument to APPROX_TOP_COUNT function cannot be greater than 100000') ELSE list_transform(list_slice(list_reverse_sort(list_transform(map_entries(histogram(struct_pack(v := {value}))), lambda e: struct_pack(n := e.value, v := e.key.v))), 1, {n}), lambda e: struct_pack(value := e.v, count := CAST(e.n AS BIGINT))) END)"
        ),
        ("JSON_QUERY" | "JSON_EXTRACT", [value]) => {
            format!("bq_internal.`json_query`({value}, '$')")
        }
        ("JSON_ARRAY_APPEND" | "JSON_ARRAY_INSERT", [value, rest @ ..]) if rest.len() >= 2 => {
            let mut pairs = rest;
            let mut each = "true".to_string();
            if rest.len() % 2 == 1 {
                let option = rest.last().unwrap();
                let (name, val) = option.split_once("=>").ok_or("invalid JSON array option")?;
                let expected = if upper == "JSON_ARRAY_INSERT" {
                    "insert_each_element"
                } else {
                    "append_each_element"
                };
                if !name.trim().eq_ignore_ascii_case(expected) {
                    return Err("invalid JSON array option");
                }
                each = val.trim().to_string();
                pairs = &rest[..rest.len() - 1];
            }
            let mut result = value.clone();
            for pair in pairs.as_chunks::<2>().0.iter() {
                result = format!(
                    "CAST(bq_json_array_mutation(CAST({result} AS VARCHAR), coalesce(CAST(to_json(CASE WHEN {each} IS NULL THEN NULL ELSE {} END) AS VARCHAR), 'null'), coalesce(CAST(to_json({}) AS VARCHAR), 'null'), coalesce({each}, false) AND ends_with(typeof({}), '[]'), {}) AS JSON)",
                    pair[0],
                    pair[1],
                    pair[1],
                    upper == "JSON_ARRAY_INSERT"
                );
            }
            result
        }
        ("JSON_SET", [value, rest @ ..]) if rest.len() >= 2 => {
            let mut pairs = rest;
            let mut create = "true".to_string();
            if rest.len() % 2 == 1 {
                let (name, option) = rest
                    .last()
                    .unwrap()
                    .split_once("=>")
                    .ok_or("invalid JSON_SET option")?;
                if !name.trim().eq_ignore_ascii_case("create_if_missing") {
                    return Err("invalid JSON_SET option");
                }
                create = option.trim().to_string();
                pairs = &rest[..rest.len() - 1];
            }
            let mut result = value.clone();
            for pair in pairs.as_chunks::<2>().0 {
                result = format!(
                    "CAST(bq_json_set(CAST({result} AS VARCHAR), coalesce(CAST(to_json({}) AS VARCHAR), 'null'), coalesce(CAST(to_json({}) AS VARCHAR), 'null'), coalesce({create}, false), ({create}) IS NULL) AS JSON)",
                    pair[0], pair[1]
                );
            }
            result
        }
        ("JSON_REMOVE", [value, paths @ ..]) if !paths.is_empty() => {
            let mut result = value.clone();
            for path in paths {
                result = format!(
                    "CAST(bq_json_remove(CAST({result} AS VARCHAR), coalesce(CAST(to_json({path}) AS VARCHAR), 'null')) AS JSON)"
                );
            }
            result
        }
        ("JSON_KEYS", [value, rest @ ..]) => {
            let mut depth = "NULL";
            let mut mode = "'strict'";
            let mut seen_depth = false;
            let mut seen_mode = false;
            for argument in rest {
                if let Some((name, value)) = argument.split_once("=>") {
                    if !name.trim().eq_ignore_ascii_case("mode") || seen_mode {
                        return Err("invalid JSON_KEYS option");
                    }
                    mode = value.trim();
                    seen_mode = true;
                } else if !seen_depth && !seen_mode {
                    depth = argument;
                    seen_depth = true;
                } else {
                    return Err("invalid JSON_KEYS argument");
                }
            }
            format!(
                "from_json(bq_json_keys(CAST({value} AS VARCHAR), coalesce(CAST(to_json({depth}) AS VARCHAR), 'null'), coalesce(CAST(to_json({mode}) AS VARCHAR), 'null')), '[\"VARCHAR\"]')"
            )
        }
        ("TEXT_ANALYZE", [value, rest @ ..]) | ("SEARCH", [value, rest @ ..]) => {
            let is_search = upper == "SEARCH";
            let (needle, options) = if is_search {
                let (needle, options) = rest.split_first().ok_or("SEARCH requires a query")?;
                (Some(needle.as_str()), options)
            } else {
                (None, rest)
            };
            let mut analyzer = "'LOG_ANALYZER'";
            let mut settings = "'{}'";
            let mut scope = "'JSON_VALUES'";
            let mut seen = std::collections::HashSet::new();
            for option in options {
                let (key, val) = option.split_once("=>").ok_or("invalid analyzer option")?;
                let key = key.trim().to_ascii_lowercase();
                if !seen.insert(key.clone()) {
                    return Err("duplicate analyzer option");
                }
                match key.as_str() {
                    "analyzer" => analyzer = val.trim(),
                    "analyzer_options" => settings = val.trim(),
                    "json_scope" if is_search => scope = val.trim(),
                    _ => return Err("invalid analyzer option"),
                }
            }
            if let Some(needle) = needle {
                format!(
                    "list_extract(list_transform([{value}], lambda v: bq_search(coalesce(CAST(to_json(v) AS VARCHAR),'null'), coalesce(CAST({needle} AS VARCHAR),''), coalesce(CAST({analyzer} AS VARCHAR),''), coalesce(CAST({settings} AS VARCHAR),''), coalesce(CAST({scope} AS VARCHAR),''), typeof(v), CAST(({needle}) IS NULL AS VARCHAR), CAST(v IS NULL AS VARCHAR))), 1)"
                )
            } else {
                format!(
                    "from_json(bq_text_analyze(CAST({value} AS VARCHAR), CAST({analyzer} AS VARCHAR), CAST({settings} AS VARCHAR)), '[\"VARCHAR\"]')"
                )
            }
        }
        ("CONTAINS_SUBSTR", [value, needle, rest @ ..]) => {
            let scope = match rest {
                [] => "'JSON_VALUES'",
                [option] => {
                    let (name, value) = option
                        .split_once("=>")
                        .ok_or("invalid CONTAINS_SUBSTR option")?;
                    if !name.trim().eq_ignore_ascii_case("json_scope") {
                        return Err("invalid CONTAINS_SUBSTR option");
                    }
                    value.trim()
                }
                _ => return Err("invalid CONTAINS_SUBSTR arguments"),
            };
            format!(
                "list_extract(list_transform([{value}], lambda v: bq_contains_substr(coalesce(CAST(to_json(v) AS VARCHAR), 'null'), typeof(v), coalesce(CAST(to_json({needle}) AS VARCHAR), 'null'), coalesce(CAST(to_json({scope}) AS VARCHAR), 'null'), v IS NULL)), 1)"
            )
        }
        ("JSON_STRIP_NULLS", [value, rest @ ..]) => {
            let mut path = "'$'";
            let mut arrays = "true";
            let mut empty = "false";
            let mut seen_path = false;
            let mut seen_arrays = false;
            let mut seen_empty = false;
            for argument in rest {
                if let Some((name, value)) = argument.split_once("=>") {
                    if name.trim().eq_ignore_ascii_case("include_arrays") && !seen_arrays {
                        arrays = value.trim();
                        seen_arrays = true;
                    } else if name.trim().eq_ignore_ascii_case("remove_empty") && !seen_empty {
                        empty = value.trim();
                        seen_empty = true;
                    } else {
                        return Err("invalid JSON_STRIP_NULLS option");
                    }
                } else if !seen_path && !seen_arrays && !seen_empty {
                    path = argument;
                    seen_path = true;
                } else {
                    return Err("invalid JSON_STRIP_NULLS argument");
                }
            }
            format!(
                "CAST(bq_json_strip(CAST({value} AS VARCHAR), coalesce(CAST(to_json({path}) AS VARCHAR), 'null'), coalesce({arrays}, false), coalesce({empty}, false), ({arrays}) IS NULL OR ({empty}) IS NULL OR ({path}) IS NULL) AS JSON)"
            )
        }
        ("JSON_VALUE_ARRAY" | "JSON_EXTRACT_STRING_ARRAY", [value]) => {
            format!("bq_internal.`json_value_array`({value}, '$')")
        }
        ("JSON_VALUE_ARRAY" | "JSON_EXTRACT_STRING_ARRAY", [value, path]) => {
            let path = if upper == "JSON_EXTRACT_STRING_ARRAY" {
                format!("bq_json_legacy_path({path})")
            } else {
                path.clone()
            };
            format!("bq_internal.`json_value_array`({value}, {path})")
        }
        (
            "LAX_BOOL" | "LAX_STRING" | "LAX_INT32" | "LAX_UINT32" | "LAX_UINT64" | "LAX_FLOAT"
            | "LAX_DOUBLE",
            [value],
        ) => {
            format!("bq_internal.`{}`({value})", upper.to_ascii_lowercase())
        }
        (
            "LAX_BOOL_ARRAY" | "LAX_STRING_ARRAY" | "LAX_INT32_ARRAY" | "LAX_INT64_ARRAY"
            | "LAX_UINT32_ARRAY" | "LAX_UINT64_ARRAY" | "LAX_FLOAT_ARRAY" | "LAX_DOUBLE_ARRAY",
            [value],
        ) => {
            let scalar = upper.strip_suffix("_ARRAY").unwrap().to_ascii_lowercase();
            format!(
                "(SELECT CASE WHEN json_type(__bq_json_array) = 'ARRAY' THEN list_transform(CAST(__bq_json_array AS JSON[]), lambda __bq_json_item: bq_internal.`{scalar}`(__bq_json_item)) END FROM (SELECT {value} AS __bq_json_array))"
            )
        }
        (
            name @ ("INT64_ARRAY" | "INT32_ARRAY" | "UINT32_ARRAY" | "UINT64_ARRAY" | "BOOL_ARRAY"
            | "STRING_ARRAY" | "FLOAT_ARRAY" | "DOUBLE_ARRAY" | "FLOAT64_ARRAY"),
            [value, options @ ..],
        ) if options.len() <= 1 => {
            let mode = if let Some(option) = options.first() {
                if !matches!(name, "DOUBLE_ARRAY" | "FLOAT64_ARRAY" | "FLOAT_ARRAY") {
                    return Err("invalid JSON array conversion argument");
                }
                let (key, mode) = option
                    .split_once("=>")
                    .ok_or("invalid JSON array conversion option")?;
                if !key.trim().eq_ignore_ascii_case("wide_number_mode")
                    || !matches!(
                        mode.trim(),
                        "'round'" | "'exact'" | "\"round\"" | "\"exact\""
                    )
                {
                    return Err("invalid JSON array conversion option");
                }
                if mode.trim().contains("exact") {
                    "'exact'"
                } else {
                    "'round'"
                }
            } else {
                "'round'"
            };
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS JSON)"
            } else {
                value
            };
            let source = names.get(false)?;
            let result = names.get(true)?;
            let item = "__bq_json_array_element";
            let scalar = match name {
                "INT64_ARRAY" => format!("bq_internal.`json_int64`({item}, {safe})"),
                "INT32_ARRAY" | "UINT32_ARRAY" | "UINT64_ARRAY" => format!(
                    "bq_internal.`json_{}`({item}, {safe})",
                    name.strip_suffix("_ARRAY").unwrap().to_ascii_lowercase()
                ),
                "FLOAT_ARRAY" => {
                    format!("bq_internal.`json_float`({item}, {mode}, {safe})")
                }
                "BOOL_ARRAY" => format!("bq_internal.`json_bool`({item}, {safe})"),
                "STRING_ARRAY" => format!("bq_internal.`json_string`({item}, {safe})"),
                _ => {
                    format!("bq_json_float64(CAST({item} AS VARCHAR), {mode}, {safe})")
                }
            };
            let null_item = if safe {
                "NULL"
            } else {
                match name {
                    "INT64_ARRAY" | "INT32_ARRAY" | "UINT32_ARRAY" | "UINT64_ARRAY" => {
                        "error('JSON input is not an integer')"
                    }
                    "BOOL_ARRAY" => "error('JSON input is not a boolean')",
                    "STRING_ARRAY" => "error('JSON input is not a string')",
                    _ => "error('JSON input is not a number')",
                }
            };
            let scalar = format!("CASE WHEN {item} IS NULL THEN {null_item} ELSE {scalar} END");
            let null_on_error = if safe {
                format!(
                    "CASE WHEN NOT main.`=`(list_count({result}), len({result})) THEN NULL ELSE {result} END"
                )
            } else {
                result.to_string()
            };
            let not_array = if safe {
                "NULL"
            } else {
                "error('JSON input is not an array')"
            };
            let converted = if !safe
                && matches!(
                    name,
                    "INT64_ARRAY" | "INT32_ARRAY" | "UINT32_ARRAY" | "UINT64_ARRAY"
                ) {
                let checked = names.get(true)?;
                let function = name.strip_suffix("_ARRAY").unwrap().to_ascii_lowercase();
                format!(
                    "list_extract(list_transform([list_transform(CAST({source} AS JSON[]), lambda {item}: CASE WHEN {item} IS NULL THEN NULL ELSE bq_internal.`json_{function}`({item}, true) END)], lambda {result}: CASE WHEN list_count({result}) = len({result}) THEN {result} ELSE list_transform([list_extract(CAST({source} AS JSON[]), list_position(list_transform({result}, lambda {checked}: {checked} IS NULL), true))], lambda {item}: {scalar}) END), 1)"
                )
            } else {
                format!(
                    "list_extract(list_transform([list_transform(CAST({source} AS JSON[]), lambda {item}: {scalar})], lambda {result}: {null_on_error}), 1)"
                )
            };
            format!(
                "list_extract(list_transform([{value}], lambda {source}: CASE WHEN NOT main.`=`(typeof({source}), 'JSON') THEN error('JSON array conversion requires JSON') WHEN {source} IS NULL THEN NULL WHEN NOT main.`=`(json_type({source}), 'ARRAY') THEN {not_array} ELSE {converted} END), 1)"
            )
        }
        (name @ ("INT32" | "UINT32" | "UINT64"), [value]) => {
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS JSON)"
            } else {
                value
            };
            format!(
                "bq_internal.`json_{}`({value}, {safe})",
                name.to_ascii_lowercase()
            )
        }
        ("STRING", [value]) => {
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS JSON)"
            } else {
                value
            };
            let binding = names.get(false)?;
            let zone = time_zone::sql().unwrap_or_else(|| "'UTC'".into());
            format!(
                "list_extract(list_transform([({value})], lambda {binding}: CASE WHEN typeof({binding}) = 'TIMESTAMP WITH TIME ZONE' THEN bq_format_timestamp_zone(epoch_us(TRY_CAST({binding} AS TIMESTAMPTZ)), {zone}) ELSE bq_internal.`string_function`({binding}, {safe}) END), 1)"
            )
        }
        ("STRING", [value, zone]) if !safe => {
            let binding = names.get(false)?;
            format!(
                "list_extract(list_transform([({value})], lambda {binding}: CASE WHEN {binding} IS NULL THEN NULL WHEN typeof({binding}) = 'TIMESTAMP WITH TIME ZONE' THEN bq_format_timestamp_zone(epoch_us(TRY_CAST({binding} AS TIMESTAMPTZ)), {zone}) ELSE error('STRING requires TIMESTAMP') END), 1)"
            )
        }
        ("INT64" | "BOOL", [value]) => {
            let value = if value.trim().eq_ignore_ascii_case("NULL") {
                "CAST(NULL AS JSON)"
            } else {
                value
            };
            format!(
                "bq_internal.`json_{}`({value}, {safe})",
                upper.to_ascii_lowercase()
            )
        }
        ("PARSE_JSON", [value]) => {
            format!(
                "list_transform([{value}], lambda v: CAST(bq_parse_json(v, 'exact', {safe}) AS JSON))[1]"
            )
        }
        ("PARSE_JSON", [value, option]) => {
            let (name, mode) = option.split_once("=>").ok_or("invalid PARSE_JSON option")?;
            if !name.trim().eq_ignore_ascii_case("wide_number_mode") {
                return Err("invalid PARSE_JSON option");
            }
            format!(
                "list_transform([struct_pack(v := {value}, m := {})], lambda x: CAST(bq_parse_json(x.v, coalesce(x.m, ''), {safe}) AS JSON))[1]",
                mode.trim()
            )
        }
        ("JSON_QUERY", [value, path]) => {
            let value = if value.trim_start().starts_with('\'') {
                format!("CAST({value} AS VARCHAR)")
            } else {
                value.clone()
            };
            format!("bq_internal.`json_query_mode`({value}, {path})")
        }
        ("JSON_EXTRACT", [value, path]) => {
            format!("bq_internal.`json_query`({value}, bq_json_legacy_path({path}))")
        }
        ("JSON_FLATTEN", [value]) => format!("bq_internal.`json_flatten`({value})"),
        ("JSON_QUERY_ARRAY" | "JSON_EXTRACT_ARRAY", [value]) => {
            format!("bq_internal.`json_query_array`({value}, '$')")
        }
        ("JSON_QUERY_ARRAY" | "JSON_EXTRACT_ARRAY", [value, path]) => {
            let path = if upper == "JSON_EXTRACT_ARRAY" {
                format!("bq_json_legacy_path({path})")
            } else {
                path.clone()
            };
            format!("bq_internal.`json_query_array`({value}, {path})")
        }
        ("EXTRACT", [arg]) => {
            let (part, source) = clause(arg, "FROM").ok_or("EXTRACT requires FROM")?;
            let value = if let Some((ts, zone)) = clause(source, "AT TIME ZONE") {
                format!("make_timestamp(bq_timezone_local(epoch_us({ts}), {zone}))")
            } else if let Some(zone) = time_zone::sql() {
                format!("bq_internal.`local_civil`({source}, {zone})")
            } else {
                format!("bq_internal.`utc_civil`({source})")
            };
            match part.trim().to_ascii_uppercase().as_str() {
                "ISOWEEK" => format!("week({value})"),
                "DAYOFWEEK" => format!("(dayofweek({value}) + 1)"),
                "WEEK" => format!("CAST(strftime({value}, '%U') AS BIGINT)"),
                "MICROSECOND" => {
                    format!("(EXTRACT(MICROSECOND FROM {value}) % 1000000)")
                }
                "MILLISECOND" => format!("(EXTRACT(MILLISECOND FROM {value}) % 1000)"),
                "DATE" | "TIME" | "DATETIME" => format!("CAST({value} AS {part})"),
                _ => format!("EXTRACT({part} FROM {value})"),
            }
        }
        ("ANY_VALUE", [arg]) => {
            let having = clause(arg, "HAVING MAX")
                .map(|(v, key)| (v, key, true))
                .or_else(|| clause(arg, "HAVING MIN").map(|(v, key)| (v, key, false)));
            if let Some((v, key, maximum)) = having {
                let simple = |value: &str| {
                    value.trim().split('.').all(|part| {
                        let mut chars = part.chars();
                        chars
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
                    })
                };
                let function = if maximum { "arg_max" } else { "arg_min" };
                if simple(v) && simple(key) {
                    let preference = if maximum { "IS NOT NULL" } else { "IS NULL" };
                    format!(
                        "CASE WHEN typeof(first({key})) IN ('FLOAT', 'DOUBLE') AND count_if(isnan(TRY_CAST({key} AS DOUBLE))) > 0 THEN NULL ELSE ({function}(struct_pack(v := {v}), struct_pack(k := bq_internal.`orderable`({key}, {key}), prefer := {v} {preference})) FILTER (WHERE {key} IS NOT NULL)).v END"
                    )
                } else {
                    format!("{function}({v}, {key})")
                }
            } else {
                format!("any_value({arg})")
            }
        }
        ("PERCENTILE_CONT" | "PERCENTILE_DISC", [value, quantile]) => {
            if !window && stat_aggregation::safe_operand(value) {
                let (q, respect) = if let Some((q, suffix)) = clause(quantile, "RESPECT NULLS") {
                    if !suffix.trim().is_empty() {
                        return Err("invalid percentile argument");
                    }
                    (q, true)
                } else if let Some((q, suffix)) = clause(quantile, "IGNORE NULLS") {
                    if !suffix.trim().is_empty() {
                        return Err("invalid percentile argument");
                    }
                    (q, false)
                } else {
                    (quantile.as_str(), false)
                };
                let q = percentile_argument(q);
                let order = format!("bq_internal.`sort_key`({value}) NULLS FIRST");
                let values = if respect {
                    format!("list({value} ORDER BY {order})")
                } else {
                    format!("list({value} ORDER BY {order}) FILTER (WHERE {value} IS NOT NULL)")
                };
                let body = if upper == "PERCENTILE_CONT" {
                    let native = "bq_internal.`percentile_respect_cont`(list_transform(__bq_pct.v, lambda __bq_p: bq_internal.`percentile_as_double`(__bq_p)), bq_internal.`percentile_as_double`(__bq_pct.q))";
                    let floating = native;
                    format!(
                        "bq_internal.`percentile_numeric_or_native`(__bq_pct.sample, __bq_pct.q, {native}, __bq_pct.v, {floating})"
                    )
                } else {
                    "bq_internal.`percentile_respect_disc`(__bq_pct.v, __bq_pct.q)".to_string()
                };
                format!(
                    "list_extract(list_transform([struct_pack(v := {values}, q := {q}, sample := first({value}))], lambda __bq_pct: {body}), 1)"
                )
            } else if let Some((q, suffix)) = clause(quantile, "RESPECT NULLS") {
                if !suffix.trim().is_empty() || !window {
                    return Err("invalid percentile window");
                }
                let q = percentile_argument(q);
                let mut open = next + 4;
                while chars.get(open).is_some_and(|c| c.is_whitespace()) {
                    open += 1;
                }
                if chars.get(open) != Some(&'(') {
                    return Err("unsupported named window");
                }
                let (_, close) = function_args(chars, open)?;
                let spec: String = chars[open + 1..close - 1].iter().collect();
                let spec = rewrite_functions_nested(&spec, depth + 1, names)?;
                *i = close;
                let function = if upper == "PERCENTILE_CONT" {
                    "percentile_respect_cont"
                } else {
                    "percentile_disc_exact"
                };
                let order = if stat_aggregation::safe_operand(value) {
                    format!("bq_internal.`sort_key`({value}) NULLS FIRST")
                } else {
                    format!("{value} NULLS FIRST")
                };
                let values = format!("list({value} ORDER BY {order}) OVER ({spec})");
                let native = format!("bq_internal.`{function}`({values}, {q})");
                if upper == "PERCENTILE_CONT" {
                    let floating = format!(
                        "bq_internal.`percentile_respect_cont`(list_transform({values}, lambda __bq_p: CAST(__bq_p AS DOUBLE)), {q})"
                    );
                    format!(
                        "bq_internal.`percentile_numeric_or_native`({value}, {q}, {native}, {values}, {floating})"
                    )
                } else {
                    native
                }
            } else {
                let q = percentile_argument(
                    clause(quantile, "IGNORE NULLS").map_or(quantile.as_str(), |(q, _)| q),
                );
                let function = if upper == "PERCENTILE_CONT" {
                    "quantile_cont"
                } else {
                    "quantile_disc"
                };
                if window && stat_aggregation::safe_operand(value) && !q.contains('?') {
                    let finish = window_clause_end(chars, next)?;
                    let over: String = chars[next..finish].iter().collect();
                    let over = rewrite_functions_nested(&over, depth + 1, names)?;
                    *i = finish;
                    let count = format!("COUNT({value}) {over}");
                    let nans = format!(
                        "COUNT(CASE WHEN typeof({value}) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST({value} AS DOUBLE)) THEN 1 END) {over}"
                    );
                    let rank = if upper == "PERCENTILE_CONT" {
                        format!(
                            "({count} > 0 AND bq_internal.`stat_lt`(CAST(floor(({q}) * ({count} - 1)) AS DOUBLE), CAST({nans} AS DOUBLE)))"
                        )
                    } else {
                        format!(
                            "bq_internal.`stat_le`(CAST(greatest(1, ceil(bq_internal.`percentile_as_double`({q}) * CAST({count} AS DOUBLE))) AS DOUBLE), CAST({nans} AS DOUBLE))"
                        )
                    };
                    let native_q = if upper == "PERCENTILE_DISC" {
                        format!("bq_internal.`percentile_as_double`({q})")
                    } else {
                        q.clone()
                    };
                    let native = format!(
                        "bq_internal.`percentile_order_result`({value}, {function}(bq_internal.`percentile_order_input`({value}), {native_q}) {over}, {rank})"
                    );
                    if upper == "PERCENTILE_CONT" {
                        let values = format!(
                            "list({value} ORDER BY bq_internal.`sort_key`({value})) FILTER (WHERE {value} IS NOT NULL) {over}"
                        );
                        let floating =
                            format!("quantile_cont(CAST({value} AS DOUBLE), {q}) {over}");
                        format!(
                            "bq_internal.`percentile_numeric_or_native`({value}, {q}, {native}, {values}, {floating})"
                        )
                    } else {
                        let values = format!(
                            "list({value} ORDER BY bq_internal.`sort_key`({value})) FILTER (WHERE {value} IS NOT NULL) {over}"
                        );
                        format!(
                            "bq_internal.`percentile_disc_result`({value}, {q}, {native}, {values})"
                        )
                    }
                } else {
                    format!("{function}({value}, {q})")
                }
            }
        }
        ("ARRAY_AGG", args) if !args.is_empty() => {
            let joined;
            let arg = if let [arg] = args {
                arg
            } else if clause(&args[0], "ORDER BY").is_some() {
                joined = args.join(", ");
                &joined
            } else {
                return Err("invalid ARRAY_AGG arguments");
            };
            if clause(arg, "GROUP BY").is_some() {
                if window {
                    return Err("unsupported multi-level ARRAY_AGG window");
                }
                return Ok((array_group::render(arg)?, safe));
            }
            if let Some((value, having)) = clause(arg, "HAVING") {
                if window || starts_distinct(value) {
                    return Err("unsupported ARRAY_AGG HAVING modifier");
                }
                let limit = clause(having, "LIMIT");
                let having = limit.map_or(having, |(expr, _)| expr);
                let order = clause(having, "ORDER BY");
                let having = order.map_or(having, |(expr, _)| expr).trim();
                let (kind, key) = having
                    .split_once(char::is_whitespace)
                    .ok_or("invalid aggregate HAVING")?;
                let extreme = if kind.eq_ignore_ascii_case("MAX") {
                    "big_max"
                } else if kind.eq_ignore_ascii_case("MIN") {
                    "big_min"
                } else {
                    return Err("invalid aggregate HAVING");
                };
                let (value, ignore_nulls) = if let Some((v, _)) = clause(value, "IGNORE NULLS") {
                    (v.trim(), true)
                } else if let Some((v, _)) = clause(value, "RESPECT NULLS") {
                    (v.trim(), false)
                } else {
                    (value.trim(), false)
                };
                let simple_column = |name: &str| {
                    name.trim().split('.').all(|part| {
                        let mut chars = part.chars();
                        chars
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
                    })
                };
                if !simple_column(value) || !simple_column(key) {
                    return Err("unsupported ARRAY_AGG HAVING expression");
                }
                let ordering = if let Some((_, order)) = order {
                    let terms = crate::lexer::split_list(order)?;
                    if terms.iter().any(|term| {
                        let mut parts = term.split_ascii_whitespace();
                        !parts.next().is_some_and(simple_column)
                            || parts.any(|part| {
                                !["ASC", "DESC", "NULLS", "FIRST", "LAST"]
                                    .iter()
                                    .any(|word| part.eq_ignore_ascii_case(word))
                            })
                    }) {
                        return Err("unsupported ARRAY_AGG HAVING ordering");
                    }
                    format!(" ORDER BY {order}")
                } else {
                    String::new()
                };
                let rows = format!("list(struct_pack(value := {value}, key := {key}){ordering})");
                let filter = if ignore_nulls {
                    " AND item.value IS NOT NULL"
                } else {
                    ""
                };
                let values = format!(
                    "list_transform(list_filter(grouped.rows, lambda item: bq_internal.`eq`(item.key, grouped.extreme){filter}), lambda item: item.value)"
                );
                let values = if let Some((_, n)) = limit {
                    if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
                        return Err("ARRAY_AGG LIMIT must be a non-negative integer");
                    }
                    format!("list_slice({values}, 1, {n})")
                } else {
                    values
                };
                return Ok((
                    format!(
                        "list_extract(list_transform([struct_pack(rows := {rows}, extreme := bq_internal.`{extreme}`({key}))], lambda grouped: list_extract(list_transform([{values}], lambda items: CASE WHEN len(items) = 0 THEN NULL ELSE items END), 1)), 1)"
                    ),
                    safe,
                ));
            }
            let limit = clause(arg, "LIMIT");
            let arg = limit.map_or(arg.as_str(), |(expr, _)| expr);
            let ordering = clause(arg, "ORDER BY");
            let aggregate_input = ordering.map_or(arg, |(input, _)| input);
            let order = if let Some((_, order)) = ordering {
                format!(" ORDER BY {}", aggregate_order::rewrite(order)?)
            } else {
                String::new()
            };
            let ignore = clause(aggregate_input, "IGNORE NULLS");
            let respect = clause(aggregate_input, "RESPECT NULLS");
            if window
                && (limit.is_some()
                    || ignore.is_some()
                    || respect.is_some()
                    || starts_distinct(arg)
                    || clause(arg, "ORDER BY").is_some())
            {
                return Err("aggregate clauses are unsupported in window ARRAY_AGG");
            }
            let list = if let Some((expression, _)) = ignore {
                let value = if starts_distinct(expression) {
                    expression[8..].trim_start()
                } else {
                    expression
                };
                if value.is_empty() {
                    return Err("invalid ARRAY_AGG expression");
                }
                format!("list({expression}{order}) FILTER (WHERE {value} IS NOT NULL)")
            } else if let Some((expression, _)) = respect {
                format!("list({expression}{order})")
            } else {
                format!("list({aggregate_input}{order})")
            };
            if let Some((_, n)) = limit {
                if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
                    return Err("ARRAY_AGG LIMIT must be a non-negative integer");
                }
                format!("CASE WHEN {n} = 0 THEN NULL ELSE list_slice({list}, 1, {n}) END")
            } else {
                list
            }
        }
        ("STRING_AGG" | "ARRAY_CONCAT_AGG", args) if !args.is_empty() => {
            if upper == "STRING_AGG"
                && args
                    .get(1)
                    .is_some_and(|arg| arg.trim().eq_ignore_ascii_case("NULL"))
            {
                return Err("Illegal NULL separator in STRING_AGG");
            }
            let joined = args.join(",");
            let limit = clause(&joined, "LIMIT");
            let (body, n) = limit.unwrap_or((&joined, ""));
            let order = clause(body, "ORDER BY");
            if window
                && (starts_distinct(body)
                    || limit.is_some()
                    || order.is_some()
                    || upper == "ARRAY_CONCAT_AGG")
            {
                return Err("invalid window aggregate clauses");
            }
            if upper == "STRING_AGG" && window {
                format!("bq_internal.`string_agg_window`({joined})")
            } else if upper == "STRING_AGG"
                && args.len() == 1
                && limit.is_none()
                && order.is_none()
                && !starts_distinct(body)
            {
                format!("bq_internal.`string_agg_native`({body})")
            } else {
                let values = order.map_or(body, |(v, _)| v);
                let items = crate::lexer::split_list(values)?;
                let [value, rest @ ..] = items.as_slice() else {
                    return Err("aggregate requires a value");
                };
                let ordering = if let Some((_, ordering)) = order {
                    let value = value.trim();
                    let expression = starts_distinct(value).then(|| value[8..].trim());
                    let order = ordering.trim();
                    let chars: Vec<char> = order.chars().collect();
                    if expression.is_some_and(|expr| expr.trim() == order)
                        && chars.first() == Some(&'\'')
                        && skip_quoted(&chars, 0) == Some(chars.len())
                    {
                        String::new()
                    } else {
                        let wrapped: Vec<char> = format!("({ordering})").chars().collect();
                        let terms = function_args(&wrapped, 0)
                            .map(|(terms, _)| terms)
                            .unwrap_or_else(|_| alloc::vec![ordering.to_string()]);
                        let terms: Vec<_> = terms
                            .into_iter()
                            .filter(|term| {
                                let chars: Vec<char> = term.trim().chars().collect();
                                !(chars.first() == Some(&'\'')
                                    && skip_quoted(&chars, 0) == Some(chars.len()))
                            })
                            .collect();
                        if terms.is_empty() {
                            String::new()
                        } else {
                            format!(" ORDER BY {}", aggregate_order::rewrite(&terms.join(", "))?)
                        }
                    }
                } else {
                    String::new()
                };
                if upper == "STRING_AGG"
                    && rest
                        .first()
                        .is_some_and(|arg| arg.trim().eq_ignore_ascii_case("NULL"))
                {
                    return Err("Illegal NULL separator in STRING_AGG");
                }
                if rest.len() > 1
                    || (upper == "ARRAY_CONCAT_AGG" && (!rest.is_empty() || starts_distinct(value)))
                {
                    return Err("invalid aggregate arguments");
                }
                let filter = if starts_distinct(value) {
                    value[8..].trim_start()
                } else {
                    value
                };
                let list = format!("list({value}{ordering}) FILTER (WHERE {filter} IS NOT NULL)");
                let list = if limit.is_some() {
                    if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
                        return Err("aggregate LIMIT must be a non-negative integer");
                    }
                    format!("list_slice({list}, 1, {n})")
                } else {
                    list
                };
                if upper == "ARRAY_CONCAT_AGG" {
                    if limit.is_some() {
                        format!("CASE WHEN {n} = 0 THEN NULL ELSE flatten({list}) END")
                    } else {
                        format!("flatten({list})")
                    }
                } else {
                    let delimiter = rest.first().map_or(String::new(), |v| {
                        format!(", COALESCE({v}, error('Illegal NULL separator in STRING_AGG'))")
                    });
                    format!("bq_aggregate_strings({list}{delimiter})")
                }
            }
        }
        ("STRUCT", fields) if !fields.is_empty() => {
            let mut result = Vec::new();
            let aliases: Vec<_> = fields
                .iter()
                .map(|field| clause(field, "AS").map(|(_, name)| name.to_ascii_lowercase()))
                .collect();
            for (i, field) in fields.iter().enumerate() {
                if let Some((expr, name)) = clause(field, "AS") {
                    if !valid_struct_alias(name) {
                        return Err("invalid STRUCT field name");
                    }
                    let name = if aliases
                        .iter()
                        .filter(|alias| alias.as_deref() == Some(&name.to_ascii_lowercase()))
                        .count()
                        > 1
                    {
                        format!("__bq_duplicate_{i}")
                    } else {
                        name.to_string()
                    };
                    result.push(format!("{name} := {expr}"));
                } else {
                    let field_name = field.trim();
                    let name = if field_name
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                        && field_name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                        && !["NULL", "TRUE", "FALSE"]
                            .iter()
                            .any(|v| field_name.eq_ignore_ascii_case(v))
                    {
                        field_name.to_string()
                    } else {
                        format!("__bq_anon_{i}")
                    };
                    result.push(format!("{name} := {field}"));
                }
            }
            format!("struct_pack({})", result.join(", "))
        }
        _ => return Err("invalid function arguments"),
    };
    Ok((value, safe))
}

fn temporal_literal(value: &str, target: &str) -> String {
    let value = value.trim();
    let chars: Vec<char> = value.chars().collect();
    if value.eq_ignore_ascii_case("NULL")
        || matches!(chars.first(), Some('\'' | '"')) && skip_quoted(&chars, 0) == Some(chars.len())
    {
        format!("CAST({value} AS {target})")
    } else {
        value.to_string()
    }
}

fn kll_named_argument<'a>(arg: &'a str, expected: &str) -> Result<&'a str, &'static str> {
    let (name, value) = arg.split_once("=>").ok_or("KLL argument must be named")?;
    if !name.trim().eq_ignore_ascii_case(expected) || value.trim().is_empty() {
        return Err("invalid KLL named argument");
    }
    Ok(value.trim())
}

#[inline(never)]
fn concat_argument(value: &str) -> String {
    let value = value.trim();
    for name in [
        "bq_internal.`string_cast`",
        "bq_internal.`safe_string_cast`",
    ] {
        if value
            .get(..name.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(name))
        {
            let chars: Vec<char> = value.chars().collect();
            let open = name.chars().count();
            if chars.get(open) == Some(&'(')
                && crate::lexer::parenthesis_end(&chars, open).ok() == Some(chars.len())
            {
                return value.to_string();
            }
        }
    }
    if let Some(zone) = time_zone::sql() {
        format!(
            "list_extract(list_transform([({value})], lambda __bq_concat_value: CASE WHEN typeof(__bq_concat_value) = 'TIMESTAMP WITH TIME ZONE' THEN cast_to_type(bq_format_timestamp_zone(epoch_us(TRY_CAST(__bq_concat_value AS TIMESTAMPTZ)), {zone}), bq_internal.`concat_one`(__bq_concat_value)) ELSE bq_internal.`concat_one`(__bq_concat_value) END), 1)"
        )
    } else {
        format!("bq_internal.`concat_one`({value})")
    }
}

#[inline(never)]
fn percentile_argument(value: &str) -> String {
    let value = value.trim();
    if value.contains(['.', 'e', 'E']) && value.parse::<f64>().is_ok() {
        format!("CAST({value} AS DOUBLE)")
    } else {
        value.to_string()
    }
}

fn rewrite_cast(
    upper: &str,
    chars: &[char],
    open: usize,
    out: &mut String,
    depth: usize,
    names: &mut RewriteNames<'_>,
) -> Result<Option<usize>, &'static str> {
    if matches!(upper, "CAST" | "SAFE_CAST") && chars.get(open) == Some(&'(') {
        let (args, end) = function_args(chars, open)?;
        let raw_arg: String = chars[open + 1..end - 1].iter().collect();
        if let Some((value, typ)) = clause(&raw_arg, "AS") {
            let typ = typ.trim();
            let upper_type = typ.to_ascii_uppercase();
            if upper_type == "INTERVAL" {
                let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
                let binding = names.get(false)?;
                let parsed =
                    format!("CAST(bq_parse_interval(CAST({binding} AS VARCHAR)) AS INTERVAL)");
                let parsed = if upper == "SAFE_CAST" {
                    format!("TRY({parsed})")
                } else {
                    parsed
                };
                out.push_str(&format!("list_extract(list_transform([{value}], lambda {binding}: CASE WHEN typeof({binding}) = 'INTERVAL' THEN CAST({binding} AS INTERVAL) ELSE {parsed} END), 1)"));
                return Ok(Some(end));
            }
            if upper_type.starts_with("MAP<") && upper_type.ends_with('>') {
                let target = structured_type(typ, 0)?;
                if value.trim().eq_ignore_ascii_case("NULL") {
                    out.push_str(&format!("CAST(NULL AS {target})"));
                } else if upper == "SAFE_CAST" {
                    return Err("SAFE_CAST to MAP is unsupported");
                } else {
                    let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
                    out.push_str(&map_cast_inline(&value, typ, depth + 1, names)?);
                }
                return Ok(Some(end));
            }
            if upper == "SAFE_CAST"
                && (upper_type.starts_with("ARRAY<") || upper_type.starts_with("STRUCT<"))
                && upper_type
                    .split("VECTOR")
                    .skip(1)
                    .any(|rest| rest.trim_start().starts_with('('))
            {
                let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
                if upper_type.starts_with("ARRAY<") {
                    let target = structured_type(typ, 0)?;
                    let binding = names.get(false)?;
                    out.push_str(&format!("list_extract(list_transform([({value})], lambda {binding}: TRY(CAST({binding} AS {target}))), 1)"));
                } else {
                    let target = typ.trim();
                    let fields = struct_type_fields(&target[7..target.len() - 1], 0)?;
                    out.push_str(&struct_cast(&value, &fields, true)?);
                }
                return Ok(Some(end));
            }
            if upper == "SAFE_CAST" && upper_type.starts_with("ARRAY<") && upper_type.ends_with('>')
            {
                let element = typ[6..typ.len() - 1].trim();
                if matches!(
                    element.to_ascii_uppercase().as_str(),
                    "INT64" | "FLOAT64" | "FLOAT" | "STRING" | "BOOL"
                ) {
                    let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
                    let binding = names.get(false)?;
                    let item = names.get(false)?;
                    let converted = rewrite_functions_nested(
                        &format!("CAST({item} AS {element})"),
                        depth + 1,
                        names,
                    )?;
                    out.push_str(&format!("list_extract(list_transform([({value})], lambda {binding}: TRY(list_transform({binding}, lambda {item}: {converted}))), 1)"));
                    return Ok(Some(end));
                }
            }
            let dimensions = if upper_type == "VECTOR" {
                Some("NULL".to_string())
            } else if upper_type.starts_with("VECTOR(") && upper_type.ends_with(')') {
                let type_chars: Vec<char> = typ[6..].chars().collect();
                let (parts, parsed_end) = function_args(&type_chars, 0)?;
                if parsed_end != type_chars.len()
                    || parts.is_empty()
                    || parts.len() > 2
                    || !parts[0].trim().parse::<u64>().is_ok_and(|n| n > 0)
                    || parts.get(1).is_some_and(|v| {
                        !matches!(
                            v.trim()
                                .trim_matches(['\'', '"'])
                                .to_ascii_uppercase()
                                .as_str(),
                            "FLOAT32"
                        )
                    })
                {
                    return Err("invalid VECTOR type");
                }
                Some(parts[0].trim().to_string())
            } else {
                None
            };
            if let Some(dimensions) = dimensions {
                if value.trim().eq_ignore_ascii_case("NULL") {
                    out.push_str("CAST(NULL AS STRUCT(__bq_vector FLOAT[]))");
                } else {
                    let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
                    out.push_str(&format!(
                        "bq_internal.`vector_cast`({value}, {dimensions}, {})",
                        upper == "SAFE_CAST"
                    ));
                }
                return Ok(Some(end));
            }
        }
        if let Some((value, typ)) = clause(&raw_arg, "AS")
            && value.trim().eq_ignore_ascii_case("NULL")
        {
            let upper_type = typ.trim().to_ascii_uppercase();
            if upper_type.starts_with("ARRAY<RANGE<") && upper_type.ends_with(">>") {
                let target = structured_type(typ.trim(), 0)?;
                out.push_str(&format!("CAST(NULL AS {target})"));
                return Ok(Some(end));
            }
            let target = match upper_type.as_str() {
                "RANGE<DATE>" => Some("STRUCT(__bq_range_start DATE, __bq_range_end DATE)"),
                "RANGE<DATETIME>" => {
                    Some("STRUCT(__bq_range_start DATETIME, __bq_range_end DATETIME)")
                }
                "RANGE<TIMESTAMP>" => {
                    Some("STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)")
                }
                "GEOGRAPHY" if cfg!(feature = "geo") => Some("GEOMETRY"),
                _ => None,
            };
            if let Some(target) = target {
                out.push_str(&format!("CAST(NULL AS {target})"));
                return Ok(Some(end));
            }
        }
        if let Some((value, typ)) = clause(&raw_arg, "AS")
            && typ.trim().eq_ignore_ascii_case("JSON")
        {
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            let safe_cast = upper == "SAFE_CAST";
            let cast = if safe_cast { "TRY_CAST" } else { "CAST" };
            let binding = names.get(false)?;
            let converted = if cfg!(feature = "geo") {
                format!(
                    "CASE WHEN contains(typeof({binding}), 'GEOMETRY') THEN CAST(bq_json_geography(CAST(to_json({binding}) AS VARCHAR), typeof({binding})) AS JSON) ELSE {cast}({binding} AS JSON) END"
                )
            } else {
                format!("{cast}({binding} AS JSON)")
            };
            out.push_str(&format!("CAST(list_extract(list_transform([{value}], lambda {binding}: bq_json_validate_cast(CAST(({converted}) AS VARCHAR), typeof({binding}), {safe_cast})), 1) AS JSON)"));
            return Ok(Some(end));
        }
        if matches!(upper, "CAST" | "SAFE_CAST")
            && let [arg] = args.as_slice()
            && let Some((before_type, typ)) = arg.trim().rsplit_once(char::is_whitespace)
            && ["DATE", "TIME", "DATETIME"]
                .iter()
                .any(|t| typ.eq_ignore_ascii_case(t))
            && (time_zone::sql().is_some()
                || typ.eq_ignore_ascii_case("DATE")
                || typ.eq_ignore_ascii_case("DATETIME")
                || typ.eq_ignore_ascii_case("TIME"))
            && let Some((value, keyword)) = before_type.trim_end().rsplit_once(char::is_whitespace)
            && keyword.eq_ignore_ascii_case("AS")
        {
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            let binding = names.get(false)?;
            let cast = if upper == "SAFE_CAST" {
                "TRY_CAST"
            } else {
                "CAST"
            };
            let epoch = format!("epoch_us(TRY_CAST({binding} AS TIMESTAMPTZ))");
            let local = time_zone::sql().map_or(epoch.clone(), |zone| {
                format!("bq_timezone_local({epoch}, {zone})")
            });
            let ordinary = if typ.eq_ignore_ascii_case("DATETIME")
                || typ.eq_ignore_ascii_case("TIME")
            {
                let function = if typ.eq_ignore_ascii_case("TIME") {
                    "time"
                } else {
                    "datetime"
                };
                let parsed = civil_parse(
                    &format!("CAST({binding} AS VARCHAR)"),
                    function,
                    upper == "SAFE_CAST",
                );
                format!(
                    "CASE WHEN main.`=`(typeof({binding}), 'VARCHAR') THEN {parsed} ELSE {cast}({binding} AS {typ}) END"
                )
            } else {
                format!("{cast}({binding} AS {typ})")
            };
            out.push_str(&format!("list_extract(list_transform([({value})], lambda {binding}: CASE WHEN main.`=`(typeof({binding}), 'TIMESTAMP WITH TIME ZONE') THEN {cast}(make_timestamp({local}) AS {typ}) ELSE {ordinary} END), 1)"));
            return Ok(Some(end));
        }
        if matches!(upper, "CAST" | "SAFE_CAST")
            && let [arg] = args.as_slice()
            && let Some((before_type, typ)) = arg.trim().rsplit_once(char::is_whitespace)
            && (typ.eq_ignore_ascii_case("TIMESTAMP") || typ.eq_ignore_ascii_case("TIMESTAMPTZ"))
            && let Some((value, keyword)) = before_type.trim_end().rsplit_once(char::is_whitespace)
            && keyword.eq_ignore_ascii_case("AS")
        {
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            let binding = names.get(false)?;
            let zone = time_zone::sql().unwrap_or_else(|| "'UTC'".to_string());
            let safe = upper == "SAFE_CAST";
            let parse = if safe {
                "bq_parse_timestamp_zone_safe"
            } else {
                "bq_parse_timestamp_zone"
            };
            let utc = if safe {
                "bq_timezone_utc_safe"
            } else {
                "bq_timezone_utc"
            };
            let cast = if safe { "TRY_CAST" } else { "CAST" };
            let parsed =
                timestamp_from_micros(&format!("{parse}(CAST({binding} AS VARCHAR), {zone})"));
            let civil = timestamp_from_micros(&format!(
                "{utc}(epoch_us({cast}({binding} AS DATETIME)), {zone})"
            ));
            let cast = format!(
                "CASE WHEN typeof({binding}) = 'VARCHAR' THEN {parsed} WHEN typeof({binding}) = 'TIMESTAMP WITH TIME ZONE' THEN {cast}({binding} AS TIMESTAMPTZ) ELSE {civil} END"
            );
            out.push_str(&format!(
                "list_extract(list_transform([({value})], lambda {binding}: {cast}), 1)"
            ));
            return Ok(Some(end));
        }
        if upper == "CAST"
            && let Some((value, typ)) = clause(&raw_arg, "AS")
        {
            let typ = typ.trim();
            if typ
                .get(..13)
                .is_some_and(|s| s.eq_ignore_ascii_case("ARRAY<STRUCT<"))
                && typ.ends_with(">>")
                && !value.trim().eq_ignore_ascii_case("NULL")
            {
                let fields = struct_type_fields(&typ[13..typ.len() - 2], 0)?;
                let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
                let converted = struct_cast_inline("__bq_array_item", &fields, false)?;
                out.push_str(&format!(
                    "list_transform({value}, lambda __bq_array_item: {converted})"
                ));
                return Ok(Some(end));
            }
        }
        if let [arg] = args.as_slice()
            && let Some((value, typ)) = clause(arg, "AS")
            && typ.trim().eq_ignore_ascii_case("GEOGRAPHY")
            && cfg!(feature = "geo")
        {
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            out.push_str(&format!("list_extract(list_transform([{value}], lambda v: CASE WHEN typeof(v) = 'GEOMETRY' THEN CAST(v AS GEOMETRY) ELSE error('invalid GEOGRAPHY cast') END), 1)"));
            return Ok(Some(end));
        }
        if upper == "CAST"
            && let Some((value, typ)) = clause(&raw_arg, "AS")
            && typ
                .trim()
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("STRUCT<"))
            && typ.trim().ends_with('>')
            && !value.trim().eq_ignore_ascii_case("NULL")
        {
            let target = typ.trim();
            let fields = struct_type_fields(&target[7..target.len() - 1], 0)?;
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            out.push_str(&struct_cast(&value, &fields, false)?);
            return Ok(Some(end));
        }
        if let [arg] = args.as_slice()
            && let Some(expression) =
                rewrite_formatted_cast(arg, upper == "SAFE_CAST", depth, names)?
        {
            out.push_str(&expression);
            return Ok(Some(end));
        }
        if let [arg] = args.as_slice()
            && let Some((before_type, typ)) = arg.trim().rsplit_once(char::is_whitespace)
            && typ.eq_ignore_ascii_case("TIMESTAMP(12)")
            && let Some((value, keyword)) = before_type.trim_end().rsplit_once(char::is_whitespace)
            && keyword.eq_ignore_ascii_case("AS")
        {
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            let safe = upper == "SAFE_CAST";
            out.push_str(&format!("(SELECT CASE WHEN v IS NULL THEN NULL ELSE struct_pack(__bq_timestamp_picos := CAST(v AS HUGEINT)) END FROM (SELECT bq_parse_pico_timestamp(CAST({value} AS VARCHAR), {safe}) AS v))"));
            return Ok(Some(end));
        }
        if let [arg] = args.as_slice()
            && let Some((before_type, typ)) = arg.trim().rsplit_once(char::is_whitespace)
            && let Some(target) = match typ.to_ascii_uppercase().as_str() {
                "STRING" => Some("VARCHAR"),
                "INT64" => Some("BIGINT"),
                "INT32" => Some("INTEGER"),
                "UINT32" => Some("UINTEGER"),
                "UINT64" => Some("UBIGINT"),
                "FLOAT64" => Some("DOUBLE"),
                "BOOL" | "BOOLEAN" => Some("BOOLEAN"),
                "NUMERIC" | "DECIMAL" => Some("DECIMAL(38,9)"),
                _ => None,
            }
            && let Some((value, keyword)) = before_type.trim_end().rsplit_once(char::is_whitespace)
            && keyword.eq_ignore_ascii_case("AS")
        {
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            let cast = if upper == "SAFE_CAST" {
                "TRY_CAST"
            } else {
                "CAST"
            };
            if target == "VARCHAR" {
                let literal: Vec<char> = value.chars().collect();
                if literal.first() == Some(&'\'') && skip_quoted(&literal, 0) == Some(literal.len())
                {
                    out.push_str(&value);
                    return Ok(Some(end));
                }
                let function = if upper == "SAFE_CAST" {
                    "safe_string_cast"
                } else {
                    "string_cast"
                };
                if let Some(zone) = time_zone::sql() {
                    let binding = names.get(false)?;
                    out.push_str(&format!("list_extract(list_transform([({value})], lambda {binding}: CASE WHEN main.`=`(typeof({binding}), 'TIMESTAMP WITH TIME ZONE') THEN bq_format_timestamp_zone(epoch_us(TRY_CAST({binding} AS TIMESTAMPTZ)), {zone}) ELSE bq_internal.`{function}`({binding}) END), 1)"));
                } else {
                    out.push_str(&format!("bq_internal.`{function}`({value})"));
                }
            } else if target == "BOOLEAN" {
                let function = if upper == "SAFE_CAST" {
                    "safe_cast_bool"
                } else {
                    "cast_bool"
                };
                out.push_str(&format!("bq_internal.`{function}`({value})"));
            } else if target == "BIGINT" {
                let function = if upper == "SAFE_CAST" {
                    "safe_cast_int64"
                } else {
                    "cast_int64"
                };
                out.push_str(&format!("bq_internal.`{function}`({value})"));
            } else if matches!(target, "INTEGER" | "UINTEGER" | "UBIGINT") {
                let function = if upper == "SAFE_CAST" {
                    "safe_cast_wide_integer"
                } else {
                    "cast_wide_integer"
                };
                out.push_str(&format!(
                    "{cast}(bq_internal.`{function}`({value}) AS {target})"
                ));
            } else {
                out.push_str(&format!(
                    "{cast}(bq_internal.`unwrap_bignumeric`({value}) AS {target})"
                ));
            }
            return Ok(Some(end));
        }
        if let [arg] = args.as_slice()
            && let Some((before_type, typ)) = arg.trim().rsplit_once(char::is_whitespace)
            && matches!(
                typ.to_ascii_uppercase().as_str(),
                "BIGNUMERIC" | "BIGDECIMAL"
            )
            && let Some((value, keyword)) = before_type.trim_end().rsplit_once(char::is_whitespace)
            && keyword.eq_ignore_ascii_case("AS")
        {
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            let safe = upper == "SAFE_CAST";
            out.push_str(&format!(
                "bq_internal.`big_cast`({value}, {safe}, false, false)"
            ));
            return Ok(Some(end));
        }
        if let [arg] = args.as_slice()
            && let Some((before_type, typ)) = arg.trim().rsplit_once(char::is_whitespace)
            && typ.eq_ignore_ascii_case("BYTES")
            && let Some((value, keyword)) = before_type.trim_end().rsplit_once(char::is_whitespace)
            && keyword.eq_ignore_ascii_case("AS")
        {
            let value = rewrite_functions_nested(value.trim(), depth + 1, names)?;
            out.push_str(&format!("bq_internal.`to_bytes`({value})"));
            return Ok(Some(end));
        }
    }
    Ok(None)
}

fn date_part(part: &str) -> Result<&str, &'static str> {
    let part = part.trim();
    if part.is_empty() || !part.chars().all(|c| c.is_ascii_alphabetic() || c == '_') {
        return Err("unsupported date part");
    }
    Ok(part)
}
fn last_day(value: &str, part: &str) -> Result<String, &'static str> {
    if let Some(offset) = week_offset(part) {
        return Ok(format!(
            "CAST({} + INTERVAL '6 days' AS DATE)",
            week_start(value, offset)
        ));
    }
    let part = part.trim().to_ascii_uppercase();
    if part == "ISOYEAR" {
        return Ok(format!(
            "CAST(date_trunc('isoyear', date_trunc('isoyear', {value}) + INTERVAL '371 days') - INTERVAL '1 day' AS DATE)"
        ));
    }
    if !["MONTH", "QUARTER", "YEAR"].contains(&part.as_str()) {
        return Err("unsupported date part");
    }
    Ok(format!(
        "CAST(date_trunc('{part}', {value}) + INTERVAL '1 {part}' - INTERVAL '1 day' AS DATE)"
    ))
}
fn take_function_namespace(out: &mut String, name: &str) -> bool {
    let start = out
        .trim_end()
        .strip_suffix('.')
        .map(str::trim_end)
        .and_then(|prefix| {
            prefix
                .get(prefix.len().saturating_sub(name.len())..)
                .filter(|suffix| suffix.eq_ignore_ascii_case(name))
                .map(|_| prefix.len() - name.len())
        })
        .filter(|start| {
            out.get(..*start)
                .and_then(|prefix| prefix.chars().next_back())
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
        });
    if let Some(start) = start {
        out.truncate(start);
        true
    } else {
        false
    }
}

fn temporal_parse(fmt: &str, value: &str, default_year: bool, safe: bool) -> String {
    let function = if safe { "try_strptime" } else { "strptime" };
    let trimmed = fmt.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    let literal = if let Some(&quote @ ('\'' | '"')) = chars.first()
        && skip_quoted(&chars, 0) == Some(chars.len())
    {
        literals::decode_string(&trimmed[1..trimmed.len() - 1], quote, true).ok()
    } else {
        None
    };
    let Some(literal) = literal else {
        return format!("{function}({value}, bq_temporal_format({fmt}))");
    };
    let mut primary = String::new();
    let mut fallback = String::new();
    let mut chars = literal.chars().peekable();
    let mut has_year = false;
    let mut variable_seconds = false;
    while let Some(c) = chars.next() {
        if c != '%' {
            primary.push(c);
            fallback.push(c);
            continue;
        }
        let Some(code) = chars.next() else {
            return format!("{function}({value}, bq_temporal_format({fmt}))");
        };
        let (first, second) = match code {
            '%' => ("%%".to_string(), "%%".to_string()),
            'F' => {
                has_year = true;
                ("%Y-%m-%d".to_string(), "%Y-%m-%d".to_string())
            }
            'T' => ("%H:%M:%S".to_string(), "%H:%M:%S".to_string()),
            'Y' | 'y' | 'C' | 'G' | 'g' | 'D' | 'x' | 'c' => {
                has_year = true;
                (format!("%{code}"), format!("%{code}"))
            }
            'E' => {
                if chars.peek() == Some(&'z') {
                    chars.next();
                    ("%z".to_string(), "%z".to_string())
                } else {
                    let mut precision = String::new();
                    while chars
                        .peek()
                        .is_some_and(|c| c.is_ascii_digit() || *c == '*')
                    {
                        precision.push(chars.next().unwrap());
                    }
                    let Some(end) = chars.next() else {
                        return format!("{function}({value}, bq_temporal_format({fmt}))");
                    };
                    if precision == "4" && end == 'Y' {
                        has_year = true;
                        ("%Y".to_string(), "%Y".to_string())
                    } else if end == 'S' && precision == "*" {
                        variable_seconds = true;
                        ("%S.%f".to_string(), "%S".to_string())
                    } else if end == 'S' && precision.parse::<u8>().is_ok_and(|v| v <= 6) {
                        let token = if precision == "0" { "%S" } else { "%S.%f" };
                        (token.to_string(), token.to_string())
                    } else {
                        return format!("{function}({value}, bq_temporal_format({fmt}))");
                    }
                }
            }
            _ => (format!("%{code}"), format!("%{code}")),
        };
        primary.push_str(&first);
        fallback.push_str(&second);
    }
    let value = if default_year && !has_year {
        primary.insert_str(0, "%Y ");
        fallback.insert_str(0, "%Y ");
        format!("('1970 ' || {value})")
    } else {
        value.to_string()
    };
    let primary = format!("'{}'", primary.replace('\'', "''"));
    if variable_seconds {
        let fallback = format!("'{}'", fallback.replace('\'', "''"));
        format!("{function}({value}, [{primary}, {fallback}])")
    } else {
        format!("{function}({value}, {primary})")
    }
}

fn parse_timestamp(fmt: &str, value: &str, zone: &str, safe: bool) -> String {
    let parsed = temporal_parse(fmt, value, true, safe);
    let convert = if safe {
        "bq_timezone_utc_safe"
    } else {
        "bq_timezone_utc"
    };
    let micros = format!(
        "CASE WHEN typeof({parsed}) = 'TIMESTAMP WITH TIME ZONE' THEN epoch_us({parsed}) ELSE {convert}(epoch_us(CAST({parsed} AS DATETIME)), {zone}) END"
    );
    timestamp_from_micros(&micros)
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
fn temporal_trunc(value: &str, part: &str) -> Result<String, &'static str> {
    let (part, offset) = if let Some(offset) = week_offset(part) {
        ("week", i32::from(offset))
    } else {
        (date_part(part)?, -1)
    };
    let zone = time_zone::sql().unwrap_or_else(|| "'UTC'".into());
    Ok(format!(
        "bq_internal.`temporal_trunc`({value}, '{part}', {offset}, {zone})"
    ))
}
fn civil_parse(value: &str, typ: &str, safe: bool) -> String {
    let suffix = if safe { "_safe" } else { "" };
    let micros = format!("bq_parse_civil_{typ}{suffix}({value})");
    if typ == "time" {
        format!("(TIME '00:00:00' + to_microseconds({micros}))")
    } else {
        format!("make_timestamp({micros})")
    }
}
fn civil_format(value: &str, fmt: &str) -> String {
    format!(
        "replace(replace(strftime({value}, bq_temporal_output_format({fmt})), chr(1) || 'Y', right(strftime({value}, '%G'), 2)), chr(1) || 'M', chr(1))"
    )
}
fn timestamp_trunc(value: &str, part: &str, zone: &str) -> Result<String, &'static str> {
    let parsed;
    let value = if value.trim().starts_with('\'') {
        let default_zone = time_zone::sql().unwrap_or_else(|| "'UTC'".into());
        parsed =
            timestamp_from_micros(&format!("bq_parse_timestamp_zone({value}, {default_zone})"));
        parsed.as_str()
    } else {
        value
    };
    let local = format!("make_timestamp(bq_timezone_local(epoch_us({value}), {zone}))");
    let truncated = if let Some(offset) = week_offset(part) {
        week_start(&local, offset)
    } else {
        format!("date_trunc('{}', {local})", date_part(part)?)
    };
    if matches!(part.trim().to_ascii_uppercase().as_str(), "HOUR" | "MINUTE") {
        Ok(timestamp_from_micros(&format!(
            "epoch_us({value}) - (epoch_us({local}) - epoch_us({truncated}))"
        )))
    } else {
        Ok(timestamp_from_micros(&format!(
            "bq_timezone_utc(epoch_us(CAST({truncated} AS DATETIME)), {zone})"
        )))
    }
}
fn timestamp_from_micros(value: &str) -> String {
    format!("CAST(CAST(make_timestamp({value}) AS VARCHAR) || '+00' AS TIMESTAMPTZ)")
}
fn valid_struct_alias(value: &str) -> bool {
    let value = value.trim();
    (!value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        || (value.starts_with('`') && value.ends_with('`') && value.len() > 2)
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
fn safe_corr_inline_window(body: &str) -> bool {
    let prefix = "bq_internal.`sort_key`(";
    let mut remainder = body;
    while let Some(start) = remainder.find(prefix) {
        if remainder[..start].contains(['(', '?', '@']) {
            return false;
        }
        let input = &remainder[start + prefix.len()..];
        let Some(end) = input.find(')') else {
            return false;
        };
        let input_name = input[..end].trim();
        if input_name.is_empty()
            || !input_name.split('.').all(|part| {
                valid_struct_alias(part) || {
                    let chars: Vec<char> = part.chars().collect();
                    chars.first() == Some(&'"') && skip_quoted(&chars, 0) == Some(chars.len())
                }
            })
        {
            return false;
        }
        remainder = &input[end + 1..];
    }
    !remainder.contains(['(', '?', '@'])
}

fn safe_corr_named_window(sql: &str, name: &str) -> bool {
    let Some((_, windows)) = clause(sql, "WINDOW") else {
        return false;
    };
    let Some((declared, definition)) = clause(windows, "AS") else {
        return false;
    };
    if !declared.eq_ignore_ascii_case(name) {
        return false;
    }
    let chars: Vec<char> = definition.chars().collect();
    if chars.first() != Some(&'(') {
        return false;
    }
    let Ok(end) = lexer::parenthesis_end(&chars, 0) else {
        return false;
    };
    !chars[1..end - 1]
        .iter()
        .any(|c| matches!(c, '(' | '?' | '@'))
        && chars[end..].iter().find(|c| !c.is_whitespace()) != Some(&',')
}

fn clause<'a>(input: &'a str, words: &str) -> Option<(&'a str, &'a str)> {
    let chars: Vec<char> = input.chars().collect();
    let mut depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '\'' | '"' | '`') {
            i = skip_quoted(&chars, i)?;
            continue;
        }
        if let Some(end) = skip_comment(&chars, i).ok()? {
            i = end;
            continue;
        }
        if c == '(' || c == '[' {
            depth += 1;
        } else if c == ')' || c == ']' {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && (i == 0 || chars[i - 1].is_whitespace()) && c.is_ascii_alphabetic()
        {
            let mut end = i;
            if words.split_ascii_whitespace().all(|word| {
                while chars.get(end).is_some_and(|c| c.is_whitespace()) {
                    end += 1;
                }
                let start = end;
                while chars.get(end).is_some_and(|c| c.is_ascii_alphabetic()) {
                    end += 1;
                }
                chars[start..end]
                    .iter()
                    .copied()
                    .map(|c| c.to_ascii_uppercase())
                    .eq(word.chars())
                    && chars.get(end).is_none_or(|c| c.is_whitespace())
            }) {
                let byte = |n: usize| chars[..n].iter().map(|c| c.len_utf8()).sum::<usize>();
                return Some((input[..byte(i)].trim_end(), input[byte(end)..].trim_start()));
            }
        }
        i += 1;
    }
    None
}

fn chained_apply_receiver(sql: &str) -> Option<usize> {
    let chars: Vec<char> = sql.chars().collect();
    let mut stack = Vec::new();
    let mut i = 0;
    let mut last = None;
    while i < chars.len() {
        if matches!(chars[i], '\'' | '"' | '`') {
            i = skip_quoted(&chars, i)?;
        } else if let Some(end) = skip_comment(&chars, i).ok()? {
            i = end;
        } else {
            if chars[i] == '(' {
                stack.push(i);
            } else if chars[i] == ')' {
                let open = stack.pop()?;
                if i + 1 == chars.len() {
                    last = Some(open);
                }
            }
            i += 1;
        }
    }
    let open = last?;
    let mut start = open;
    while start > 0
        && (chars[start - 1].is_ascii_alphanumeric() || matches!(chars[start - 1], '_' | '.' | '`'))
    {
        start -= 1;
    }
    let name: String = chars[start..open].iter().collect();
    if ["SELECT", "WHEN", "THEN", "ELSE", "WHERE", "BY"]
        .iter()
        .any(|keyword| name.eq_ignore_ascii_case(keyword))
    {
        start = open;
    }
    Some(chars[..start].iter().map(|c| c.len_utf8()).sum())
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
                let mut start = i;
                while start > 0
                    && i - start < 2
                    && matches!(bytes[start - 1], b'b' | b'B' | b'r' | b'R')
                {
                    start -= 1;
                }
                if start < i
                    && start > 0
                    && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
                {
                    start = i;
                }
                return Some(start);
            }
        }
        return None;
    }
    subscript_operand(out).map(|v| v.0)
}
fn offset_word(chars: &[char], mut i: usize, allow_as: bool) -> Option<(String, usize)> {
    loop {
        if chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        } else if let Some(end) = lexer::skip_comment(chars, i).ok()? {
            i = end;
        } else {
            break;
        }
    }
    let start = i;
    if chars.get(i) == Some(&'`') {
        i = skip_quoted(chars, i)?;
    } else {
        if !chars
            .get(i)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
        {
            return None;
        }
        i += 1;
        while chars
            .get(i)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
        {
            i += 1;
        }
    }
    let word: String = chars[start..i].iter().collect();
    if allow_as && word.eq_ignore_ascii_case("AS") {
        offset_word(chars, i, false)
    } else {
        Some((word, i))
    }
}

fn struct_index(argument: &str) -> Result<usize, &'static str> {
    let argument = argument.trim();
    let literal = if argument
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("CAST("))
        && argument.ends_with(')')
    {
        let inner = &argument[5..argument.len() - 1];
        if let Some((value, ty)) = inner.rsplit_once(" AS ") {
            if ty.trim().eq_ignore_ascii_case("BIGINT") {
                value.trim()
            } else {
                argument
            }
        } else {
            argument
        }
    } else {
        argument
    };
    literal
        .parse()
        .map_err(|_| "struct index must be a constant")
}

fn subscript_operand(out: &str) -> Option<(usize, bool)> {
    let mut start = out.len();
    let mut chars = out.char_indices().rev().peekable();
    while let Some(&(pos, c)) = chars.peek() {
        if (c == ')' || c == ']') && (start == out.len() || out[start..].starts_with('.')) {
            let open = if c == ']' { '[' } else { '(' };
            let mut depth = 0;
            for (i, token) in chars.by_ref() {
                if token == c {
                    depth += 1;
                } else if token == open {
                    depth -= 1;
                    if depth == 0 {
                        start = i;
                        break;
                    }
                }
            }
            if depth != 0 {
                return None;
            }
            if c == ']' {
                return Some((start, true));
            }
        } else if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '@' | '?' | '`') {
            start = pos;
            chars.next();
        } else {
            break;
        }
    }
    (start != out.len()).then_some((start, false))
}
fn regex_extract(
    value: &str,
    pattern: &str,
    position: &str,
    occurrence: &str,
    safe: bool,
) -> String {
    let expression = format!("bq_regexp_extract({value}, {pattern}, {position}, {occurrence})");
    if safe {
        format!("TRY({expression})")
    } else {
        expression
    }
}

pub fn first_keyword(sql: &str) -> &str {
    split_keyword(sql).0
}

pub fn split_keyword(mut sql: &str) -> (&str, &str) {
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
    let end = sql
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(sql.len());
    sql.split_at(end)
}

pub fn is_dml(sql: &str) -> bool {
    let word = first_keyword(sql);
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

fn struct_type_fields(input: &str, depth: usize) -> Result<Vec<(String, String)>, &'static str> {
    if depth > 64 {
        return Err("struct type nesting limit exceeded");
    }
    let mut parts = Vec::new();
    let mut start = 0;
    let mut nesting = 0usize;
    for (i, c) in input.char_indices() {
        match c {
            '<' | '(' => nesting += 1,
            '>' | ')' => nesting = nesting.checked_sub(1).ok_or("invalid struct type")?,
            ',' if nesting == 0 => {
                parts.push(input[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if nesting != 0 {
        return Err("invalid struct type");
    }
    parts.push(input[start..].trim());
    let parsed: Vec<_> = parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            let split = if part
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("STRUCT<"))
            {
                None
            } else {
                part.find(char::is_whitespace)
            };
            let (name, ty) = if let Some(at) = split {
                (part[..at].to_string(), part[at..].trim())
            } else {
                (format!("__bq_anon_{i}"), *part)
            };
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err("invalid struct field name");
            }
            let ty = structured_type(ty, depth + 1)?;
            Ok((name, ty))
        })
        .collect::<Result<_, &'static str>>()?;
    Ok(parsed
        .iter()
        .enumerate()
        .map(|(i, (name, ty))| {
            let name = if parsed
                .iter()
                .filter(|(other, _)| other.eq_ignore_ascii_case(name))
                .count()
                > 1
            {
                format!("__bq_duplicate_{i}")
            } else {
                name.clone()
            };
            (name, ty.clone())
        })
        .collect())
}

pub fn translate_structured_type(ty: &str) -> Result<String, &'static str> {
    structured_type(ty, 0)
}

fn structured_type(ty: &str, depth: usize) -> Result<String, &'static str> {
    let ty = ty.trim();
    if depth > 64 {
        return Err("struct type nesting limit exceeded");
    }
    if ty.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("MAP<")) && ty.ends_with('>') {
        let chars: Vec<char> = format!("({})", &ty[4..ty.len() - 1]).chars().collect();
        let (parts, _) = function_args(&chars, 0)?;
        if parts.len() != 2 {
            return Err("MAP requires key and value types");
        }
        let key = structured_type(&parts[0], depth + 1)?;
        let value = structured_type(&parts[1], depth + 1)?;
        Ok(format!(
            "STRUCT(__bq_map STRUCT(key {key}, value {value})[])"
        ))
    } else if ty
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("STRUCT<"))
        && ty.ends_with('>')
    {
        let fields = struct_type_fields(&ty[7..ty.len() - 1], depth + 1)?;
        Ok(format!(
            "STRUCT({})",
            fields
                .iter()
                .map(|(n, t)| format!("{n} {t}"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    } else if ty
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("RANGE<"))
        && ty.ends_with('>')
    {
        let element = match ty[6..ty.len() - 1].trim().to_ascii_uppercase().as_str() {
            "DATE" => "DATE",
            "DATETIME" => "DATETIME",
            "TIMESTAMP" => "TIMESTAMPTZ",
            _ => return Err("unsupported range element type"),
        };
        Ok(format!(
            "STRUCT(__bq_range_start {element}, __bq_range_end {element})"
        ))
    } else if ty
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("ARRAY<"))
        && ty.ends_with('>')
    {
        Ok(format!(
            "{}[]",
            structured_type(&ty[6..ty.len() - 1], depth + 1)?
        ))
    } else if ty.eq_ignore_ascii_case("VECTOR") {
        Ok("STRUCT(__bq_vector FLOAT[])".into())
    } else if ty
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("VECTOR("))
        && ty.ends_with(')')
    {
        let dims = ty[7..ty.len() - 1]
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("invalid VECTOR dimensions")?;
        Ok(format!("STRUCT(__bq_vector FLOAT[{dims}])"))
    } else {
        struct_scalar_type(ty)
            .map(str::to_string)
            .ok_or("unsupported struct field type")
    }
}

fn map_cast_inline(
    value: &str,
    ty: &str,
    depth: usize,
    names: &mut RewriteNames<'_>,
) -> Result<String, &'static str> {
    if depth > 64 {
        return Err("map type nesting limit exceeded");
    }
    let ty = ty.trim();
    let chars: Vec<char> = format!("({})", &ty[4..ty.len() - 1]).chars().collect();
    let (parts, _) = function_args(&chars, 0)?;
    if parts.len() != 2 {
        return Err("MAP requires key and value types");
    }
    let target = structured_type(ty, depth + 1)?;
    let entry = format!("__bq_map_cast_entry_{depth}");
    let map = format!("__bq_map_cast_value_{depth}");
    let key = map_cast_field(&format!("{entry}.key"), &parts[0], depth + 1, names)?;
    let val = map_cast_field(&format!("{entry}.value"), &parts[1], depth + 1, names)?;
    Ok(format!(
        "list_extract(list_transform([{value}], lambda {map}: CASE WHEN {map} IS NULL THEN CAST(NULL AS {target}) ELSE bq_internal.`map_from_array`(list_transform({map}.__bq_map, lambda {entry}: struct_pack(key := {key}, value := {val}))) END), 1)"
    ))
}

fn map_cast_field(
    value: &str,
    target: &str,
    depth: usize,
    names: &mut RewriteNames<'_>,
) -> Result<String, &'static str> {
    if depth > 64 {
        return Err("map type nesting limit exceeded");
    }
    let target = target.trim();
    if target
        .get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("MAP<"))
        && target.ends_with('>')
    {
        return map_cast_inline(value, target, depth + 1, names);
    }
    if target.contains('(') {
        return Err("parameterized MAP cast is unsupported");
    }
    if target
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("STRUCT<"))
        && target.ends_with('>')
    {
        let input = &target[7..target.len() - 1];
        let fields = struct_type_fields(input, depth + 1)?;
        let parts = crate::lexer::split_list(input)?;
        let binding = format!("__bq_map_cast_struct_{depth}");
        let mut output = Vec::new();
        for (index, (part, (name, _))) in parts.iter().zip(&fields).enumerate() {
            let part = part.trim();
            let ty = if ["STRUCT<", "ARRAY<", "MAP<", "RANGE<"]
                .iter()
                .any(|prefix| {
                    part.get(..prefix.len())
                        .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
                }) {
                part
            } else if let Some(at) = part.find(char::is_whitespace) {
                part[at..].trim()
            } else {
                part
            };
            let field = format!("struct_extract_at({binding}, {})", index + 1);
            let converted = map_cast_field(&field, ty, depth + 1, names)?;
            output.push(format!("`{name}` := {converted}"));
        }
        let physical = structured_type(target, depth + 1)?;
        return Ok(format!(
            "list_extract(list_transform([{value}], lambda {binding}: CASE WHEN len(struct_keys({binding})) <> {} THEN error('struct cast field count mismatch') WHEN {binding} IS NULL THEN CAST(NULL AS {physical}) ELSE struct_pack({}) END), 1)",
            fields.len(),
            output.join(", ")
        ));
    }
    if target
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("ARRAY<"))
    {
        return Err("array MAP cast is unsupported");
    }
    rewrite_functions_nested(&format!("CAST({value} AS {target})"), depth + 1, names)
}

fn struct_cast_inline(
    value: &str,
    fields: &[(String, String)],
    safe: bool,
) -> Result<String, &'static str> {
    let mut output = Vec::new();
    for (index, (name, ty)) in fields.iter().enumerate() {
        let field = format!("struct_extract_at({value}, {})", index + 1);
        let converted = if ty == "STRUCT(__bq_bignumeric VARCHAR)" {
            format!("bq_internal.`big_cast`({field}, false, false, false)")
        } else if safe && ty.starts_with("STRUCT(__bq_vector FLOAT[") {
            format!("TRY(CAST({field} AS {ty}))")
        } else if ty.starts_with("STRUCT(") && ty.ends_with(')') {
            let chars: Vec<char> = ty[6..].chars().collect();
            let (parts, _) = function_args(&chars, 0)?;
            let nested = parts
                .iter()
                .map(|part| {
                    let (name, ty) = part
                        .trim()
                        .split_once(' ')
                        .ok_or("invalid struct field type")?;
                    Ok((name.to_string(), ty.to_string()))
                })
                .collect::<Result<Vec<_>, &'static str>>()?;
            struct_cast_inline(&field, &nested, safe)?
        } else {
            format!(
                "{}({field} AS {ty})",
                if safe { "TRY_CAST" } else { "CAST" }
            )
        };
        output.push(format!("`{name}` := {converted}"));
    }
    let target = format!(
        "STRUCT({})",
        fields
            .iter()
            .map(|(name, ty)| format!("`{name}` {ty}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(format!(
        "CASE WHEN len(struct_keys({value})) <> {} THEN error('struct cast field count mismatch') WHEN {value} IS NULL THEN CAST(NULL AS {target}) ELSE struct_pack({}) END",
        fields.len(),
        output.join(", ")
    ))
}

fn struct_cast(
    value: &str,
    fields: &[(String, String)],
    safe: bool,
) -> Result<String, &'static str> {
    let expression = struct_cast_inline("__bq_cast_value", fields, safe)?;
    Ok(format!(
        "(SELECT {expression} FROM (SELECT {value} AS __bq_cast_value))"
    ))
}

fn struct_scalar_type(ty: &str) -> Option<&'static str> {
    let upper = ty.to_ascii_uppercase();
    if let Some((kind, size)) = upper.split_once('(')
        && matches!(kind, "STRING" | "BYTES")
        && let Some(size) = size.strip_suffix(')')
        && size.parse::<u64>().is_ok_and(|size| size > 0)
    {
        return Some(if kind == "STRING" { "VARCHAR" } else { "BLOB" });
    }
    match upper.as_str() {
        "INT64" | "BIGINT" => Some("BIGINT"),
        "INT32" => Some("INTEGER"),
        "UINT32" => Some("UINTEGER"),
        "UINT64" => Some("UBIGINT"),
        "FLOAT" => Some("FLOAT"),
        "FLOAT64" | "DOUBLE" => Some("DOUBLE"),
        "STRING" | "VARCHAR" => Some("VARCHAR"),
        "BOOL" | "BOOLEAN" => Some("BOOLEAN"),
        "BYTES" | "BLOB" => Some("BLOB"),
        "JSON" => Some("JSON"),
        "UUID" => Some("UUID"),
        "NUMERIC" => Some("DECIMAL(38,9)"),
        "BIGNUMERIC" => Some("STRUCT(__bq_bignumeric VARCHAR)"),
        "VECTOR" => Some("STRUCT(__bq_vector FLOAT[])"),
        "DATE" => Some("DATE"),
        "DATETIME" => Some("TIMESTAMP"),
        "TIMESTAMP" => Some("TIMESTAMPTZ"),
        "TIME" => Some("TIME"),
        "INTERVAL" => Some("INTERVAL"),
        _ => None,
    }
}

#[cfg(test)]
mod scanner_tests {
    use super::{function_args, subscript_content};
    use alloc::{string::String, vec::Vec};

    #[test]
    fn delimiters_inside_quotes_do_not_end_arguments_or_subscripts() {
        let chars: Vec<char> = r#"('a,''),[', nested("x,]"), `a``)b`)"#.chars().collect();
        let (args, end) = function_args(&chars, 0).unwrap();
        assert_eq!(args.len(), 3);
        assert_eq!(end, chars.len());

        let chars: Vec<char> = r#"['a]'',x', nested["z]"]]"#.chars().collect();
        let (content, end) = subscript_content(&chars, 0).unwrap();
        assert_eq!(content, String::from(r#"'a]'',x', nested["z]"]"#));
        assert_eq!(end, chars.len());
        assert!(subscript_content(&['[', '\'', ']'], 0).is_none());
    }
}
