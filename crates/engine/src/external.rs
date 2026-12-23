use crate::{Engine, Error, Result, lex};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

pub(super) fn relation_indices(tokens: &[lex::Token]) -> Vec<usize> {
    let mut stack = vec![(false, false)];
    let mut result = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.keyword("(") {
            stack.push((false, false));
            continue;
        }
        if token.keyword(")") {
            if stack.len() > 1 {
                stack.pop();
            }
            continue;
        }
        let state = stack.last_mut().unwrap();
        if token.keyword("SELECT") {
            *state = (true, false);
        } else if state.0 && token.keyword("FROM") {
            state.1 = true;
            result.push(index + 1);
        } else if state.1 && (token.keyword("JOIN") || token.keyword(",")) {
            result.push(index + 1);
        } else if state.1
            && [
                "WHERE",
                "GROUP",
                "HAVING",
                "QUALIFY",
                "WINDOW",
                "ORDER",
                "LIMIT",
                "UNION",
                "INTERSECT",
                "EXCEPT",
            ]
            .iter()
            .any(|word| token.keyword(word))
        {
            state.1 = false;
        }
    }
    result
}
pub(super) fn temporary_name(prefix: &str) -> String {
    format!("__bq_{prefix}_{}", NEXT.fetch_add(1, Ordering::Relaxed))
}
pub(super) fn relations<'a>(
    tokens: &'a [lex::Token],
    project: &'a str,
    dataset: Option<&'a str>,
) -> Vec<(&'a str, &'a str, &'a str)> {
    let ctes = crate::script::cte_scopes(tokens, &lex::depths(tokens));
    relation_indices(tokens)
        .into_iter()
        .filter_map(|index| {
            let (table, end) = lex::table_reference(tokens, index, project, dataset)?;
            if end == index + 1
                && !tokens[index].text.contains('.')
                && ctes.iter().any(|(name, start, end)| {
                    *start <= index && index < *end && name.eq_ignore_ascii_case(table.2)
                })
            {
                None
            } else {
                Some(table)
            }
        })
        .collect()
}

pub(super) struct Source {
    pub physical: String,
    pub name: String,
    pub fields: Vec<Value>,
    pub rows: Vec<Value>,
}

pub(super) fn fetch(
    engine: &Engine,
    project: &str,
    dataset: Option<&str>,
    sql: &str,
) -> Result<Vec<Source>> {
    let Some(loader) = &engine.external_loader else {
        return Ok(Vec::new());
    };
    let tokens = lex::tokens(sql, true);
    let mut sources = Vec::<Source>::new();
    for (p, d, t) in relations(&tokens, project, dataset) {
        let Ok(resource) = engine.get_table(p, d, t) else {
            continue;
        };
        if resource["type"] != "EXTERNAL" {
            continue;
        }
        let physical = googlesql::tbl(p, d, t);
        if sources.iter().any(|s| s.physical == physical) {
            continue;
        }
        let fields = resource["schema"]["fields"]
            .as_array()
            .ok_or_else(|| Error::Invalid("external table schema required".into()))?
            .clone();
        let rows = loader(&resource)?;
        let name = temporary_name("external");
        sources.push(Source {
            physical,
            name,
            fields,
            rows,
        });
    }
    Ok(sources)
}

pub(super) fn rewrite(sql: &str, sources: &[Source]) -> Result<String> {
    let tokens = lex::tokens(sql, false);
    let mut edits = Vec::new();
    for index in relation_indices(&tokens) {
        let Some(next) = tokens.get(index) else {
            continue;
        };
        for source in sources {
            if sql[next.start..].starts_with(&source.physical) {
                let end = next.start + source.physical.len();
                let following = tokens.iter().find(|token| token.start >= end);
                let needs_alias = following.is_none_or(|token| {
                    !token.quoted
                        && matches!(
                            token.text.to_ascii_uppercase().as_str(),
                            ")" | ","
                                | "WHERE"
                                | "GROUP"
                                | "HAVING"
                                | "ORDER"
                                | "LIMIT"
                                | "QUALIFY"
                                | "JOIN"
                                | "LEFT"
                                | "RIGHT"
                                | "FULL"
                                | "INNER"
                                | "CROSS"
                                | "UNION"
                                | "EXCEPT"
                                | "INTERSECT"
                                | "ON"
                        )
                });
                let mut replacement = googlesql::ident(&source.name);
                if needs_alias {
                    let original = lex::tokens(&source.physical, false);
                    if let Some(table) = original.last() {
                        replacement.push_str(&format!(" AS {}", googlesql::ident(&table.text)));
                    }
                }
                edits.push((next.start, end, replacement));
            }
        }
    }
    for source in sources {
        if !edits
            .iter()
            .any(|(_, _, name)| name.starts_with(&googlesql::ident(&source.name)))
        {
            return Err(Error::Invalid("external table could not be bound".into()));
        }
    }
    let mut result = sql.to_owned();
    for (start, end, name) in edits.into_iter().rev() {
        result.replace_range(start..end, &name);
    }
    Ok(result)
}

pub(super) struct Temporary<'a> {
    db: &'a duckdb::Connection,
    names: Vec<String>,
}
impl<'a> Temporary<'a> {
    pub fn create(db: &'a duckdb::Connection, sources: &[Source]) -> Result<Self> {
        let mut guard = Self {
            db,
            names: Vec::new(),
        };
        for source in sources {
            let cols = source
                .fields
                .iter()
                .map(crate::catalog::column_definition)
                .collect::<Result<Vec<_>>>()?;
            db.execute_batch(&format!(
                "CREATE TEMP TABLE {} ({})",
                googlesql::ident(&source.name),
                cols.join(",")
            ))?;
            guard.names.push(source.name.clone());
            Engine::append_rows(db, "", &source.name, &source.fields, source.rows.iter())?;
        }
        Ok(guard)
    }
}
impl Drop for Temporary<'_> {
    fn drop(&mut self) {
        for name in &self.names {
            let _ = self.db.execute_batch(&format!(
                "DROP TABLE IF EXISTS temp.main.{}",
                googlesql::ident(name)
            ));
        }
    }
}
