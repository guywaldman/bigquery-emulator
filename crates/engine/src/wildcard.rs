use crate::{Error, Result};
use duckdb::{Connection, params};
use googlesql::ident;
use std::collections::HashMap;

use crate::lex::tokens;

pub(crate) fn expand(db: &Connection, sql: String) -> Result<String> {
    if !sql.contains("*\"") {
        return Ok(sql);
    }
    let tokens = tokens(&sql, false);
    let suffix = tokens
        .iter()
        .any(|t| t.text.eq_ignore_ascii_case("_TABLE_SUFFIX"));
    let mut replacements = Vec::new();
    let mut aliases = Vec::new();
    for (index, window) in tokens.windows(3).enumerate() {
        let [schema, dot, table] = window else {
            unreachable!()
        };
        if !schema.quoted || !schema.text.starts_with("bq_") || dot.text != "." || !table.quoted {
            continue;
        }
        let Some(prefix) = table.text.strip_suffix('*') else {
            continue;
        };
        let replacement = union(db, &schema.text, prefix, suffix)?;
        let mut next = index + 3;
        if tokens
            .get(next)
            .is_some_and(|t| t.text.eq_ignore_ascii_case("AS"))
        {
            next += 1;
        }
        if let Some(alias) = tokens.get(next).filter(|t| {
            t.quoted
                || (!matches!(
                    t.text.to_ascii_uppercase().as_str(),
                    "WHERE"
                        | "JOIN"
                        | "LEFT"
                        | "RIGHT"
                        | "FULL"
                        | "INNER"
                        | "CROSS"
                        | "ON"
                        | "GROUP"
                        | "ORDER"
                        | "LIMIT"
                        | "UNION"
                        | "HAVING"
                        | "QUALIFY"
                ) && t
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_'))
        }) {
            aliases.push(alias.text.to_ascii_lowercase());
        }
        replacements.push((schema.start, table.end, replacement));
    }
    if replacements.is_empty() {
        return Ok(sql);
    }
    if suffix {
        for (index, token) in tokens.iter().enumerate() {
            if token.text != "*" || token.quoted {
                continue;
            }
            let prev = index.checked_sub(1).map(|i| &tokens[i]);
            let unqualified = prev.is_some_and(|t| {
                t.text.eq_ignore_ascii_case("SELECT")
                    || t.text.eq_ignore_ascii_case("DISTINCT")
                    || t.text.eq_ignore_ascii_case("ALL")
                    || t.text == ","
            });
            let qualified = index >= 2
                && tokens[index - 1].text == "."
                && aliases.contains(&tokens[index - 2].text.to_ascii_lowercase());
            if unqualified {
                replacements.push((
                    token.start,
                    token.end,
                    "COLUMNS(lambda c: lower(c) != '_table_suffix')".into(),
                ));
            } else if qualified {
                replacements.push((token.end, token.end, " EXCLUDE (_TABLE_SUFFIX)".into()));
            }
        }
    }
    replacements.sort_by_key(|(start, _, _)| *start);
    let mut out = String::with_capacity(sql.len());
    let mut last = 0;
    for (start, end, replacement) in replacements {
        if start < last {
            continue;
        }
        out.push_str(&sql[last..start]);
        out.push_str(&replacement);
        last = end;
    }
    out.push_str(&sql[last..]);
    Ok(out)
}

fn union(db: &Connection, schema: &str, prefix: &str, suffix: bool) -> Result<String> {
    let views: i64 = db.query_row(
        "SELECT count(*) FROM duckdb_views() WHERE schema_name = ? AND starts_with(view_name, ?)",
        params![schema, prefix],
        |r| r.get(0),
    )?;
    if views > 0 {
        return Err(Error::Invalid("wildcard matches a view".into()));
    }
    let mut stmt = db.prepare("SELECT t.table_name, c.column_name, c.data_type FROM (SELECT table_name, table_oid FROM duckdb_tables() WHERE schema_name = ? AND starts_with(table_name, ?) ORDER BY table_oid DESC LIMIT 1001) t LEFT JOIN duckdb_columns() c ON c.table_oid = t.table_oid ORDER BY t.table_oid DESC, c.column_index")?;
    let rows = stmt.query_map(params![schema, prefix], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    })?;
    let mut tables = Vec::<String>::new();
    let mut latest = Vec::new();
    let mut types = HashMap::new();
    for row in rows {
        let (table, name, typ) = row?;
        if tables.last() != Some(&table) {
            tables.push(table);
            if tables.len() > 1000 {
                return Err(Error::Invalid(
                    "wildcard matches more than 1000 tables".into(),
                ));
            }
        }
        if let (Some(name), Some(typ)) = (name, typ) {
            if suffix && name.eq_ignore_ascii_case("_TABLE_SUFFIX") {
                return Err(Error::Invalid(
                    "wildcard table contains _TABLE_SUFFIX column".into(),
                ));
            }
            let key = name.to_ascii_lowercase();
            if let Some(previous) = types.insert(key, typ.clone())
                && previous != typ
            {
                return Err(Error::Invalid(format!(
                    "incompatible wildcard column {name}"
                )));
            }
            if tables.len() == 1 {
                latest.push(ident(&name));
            }
        }
    }
    if tables.is_empty() {
        return Err(Error::NotFound("wildcard matches no tables".into()));
    }
    if suffix {
        latest.push("_TABLE_SUFFIX".into());
    }
    let arms = tables
        .iter()
        .map(|table| {
            let suffix_column = if suffix {
                let value = table.strip_prefix(prefix).unwrap();
                format!(", '{}' AS _TABLE_SUFFIX", value.replace('\'', "''"))
            } else {
                String::new()
            };
            format!(
                "SELECT *{suffix_column} FROM {}.{}",
                ident(schema),
                ident(table)
            )
        })
        .collect::<Vec<_>>();
    Ok(format!(
        "(SELECT {} FROM ({}))",
        latest.join(", "),
        arms.join(" UNION ALL BY NAME ")
    ))
}
