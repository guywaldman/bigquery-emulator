mod catalog;
mod coerce;
mod dml;
mod expr;
mod scan;

use crate::{Engine, Result, types};
use bigquerysql::{AnalyzeOptions, QueryParameters, resolved::TableScan};
use serde_json::Value;
use std::cell::RefCell;

pub(super) fn on_parser_stack<T>(f: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(
        bigquerysql::REQUIRED_STACK_SIZE + 256 * 1024,
        8 * 1024 * 1024,
        f,
    )
}

struct Lowerer<'a> {
    parameters: &'a [Value],
    used_parameters: RefCell<Vec<usize>>,
    column_overrides: std::collections::HashMap<usize, String>,
}

impl Lowerer<'_> {
    fn column(&self, id: usize) -> String {
        self.column_overrides
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("c{id}"))
    }

    fn table(&self, table: &TableScan) -> Option<String> {
        Some(table.table.name().to_owned())
    }

    fn parameter(&self, name: &str, position: usize) -> Option<String> {
        let index = if name.is_empty() {
            position.checked_sub(1)?
        } else {
            self.parameters.iter().position(|p| {
                p["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            })?
        };
        self.parameters.get(index)?;
        let mut used = self.used_parameters.borrow_mut();
        let position = match used.iter().position(|i| *i == index) {
            Some(position) => position,
            None => {
                used.push(index);
                used.len() - 1
            }
        };
        Some(format!("${}", position + 1))
    }
}

#[cfg(test)]
fn resolved_query(
    engine: &Engine,
    dataset: Option<&str>,
    sql: &str,
    config: &Value,
) -> crate::QueryResult {
    assert!(
        try_prepare(engine, "p", dataset, sql, config).is_some(),
        "not lowered: {sql}"
    );
    engine
        .query("p", sql, config)
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

pub(super) struct Binder<'a> {
    pub engine: &'a Engine,
    pub db: Option<&'a duckdb::Connection>,
    pub project: &'a str,
    pub dataset: Option<&'a str>,
    pub config: &'a Value,
}

impl Binder<'_> {
    fn try_prepare(&self, sql: &str) -> Option<Result<(String, Vec<duckdb::types::Value>)>> {
        let Self {
            engine,
            db,
            project,
            dataset,
            config,
        } = *self;
        if sql.len() > 16384
            || engine
                .cancellation
                .as_ref()
                .is_some_and(|c| c.is_cancelled())
        {
            return None;
        }
        let tokens = crate::lex::tokens(sql, true);
        let interval_string = tokens.iter().any(|t| t.keyword("INTERVAL"))
            && tokens
                .iter()
                .any(|t| t.keyword("CAST") || t.keyword("SAFE_CAST"))
            && tokens.iter().any(|t| t.keyword("STRING"));
        let numeric_set = tokens
            .iter()
            .any(|t| t.keyword("NUMERIC") || t.keyword("BIGNUMERIC"))
            && tokens
                .iter()
                .any(|t| t.keyword("UNION") || t.keyword("INTERSECT") || t.keyword("EXCEPT"))
            && tokens.iter().any(|t| {
                if t.quoted {
                    return false;
                }
                let text = t.text.to_ascii_lowercase();
                text.split_once('e').is_some_and(|(mantissa, exponent)| {
                    !mantissa.is_empty()
                        && mantissa.bytes().all(|c| c.is_ascii_digit())
                        && exponent.bytes().all(|c| c.is_ascii_digit())
                })
            });
        if interval_string
            || numeric_set
            || tokens
                .windows(2)
                .filter(|pair| {
                    pair[0].text == "|"
                        && !pair[0].quoted
                        && pair[1].text == ">"
                        && !pair[1].quoted
                        && pair[0].end == pair[1].start
                })
                .take(65)
                .count()
                > 64
        {
            return None;
        }
        if tokens.len() > 2048 {
            return None;
        }
        let mut depth = 0usize;
        for token in &tokens {
            if token.quoted {
                continue;
            }
            if token.text == "(" {
                depth += 1;
                if depth > 32 {
                    return None;
                }
            }
            if token.text == ")" {
                depth = depth.saturating_sub(1);
            }
        }
        let parameters = config["queryParameters"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut named = Vec::new();
        let mut positional = Vec::new();
        for parameter in parameters {
            let ty = catalog::parameter_type(&parameter["parameterType"], 0)?;
            if let Some(name) = parameter["name"].as_str() {
                named.push((name, ty));
            } else {
                positional.push(ty);
            }
        }
        if !named.is_empty() && !positional.is_empty() {
            return None;
        }
        if named.iter().enumerate().any(|(i, (n, _))| {
            named[..i]
                .iter()
                .any(|(other, _)| n.eq_ignore_ascii_case(other))
        }) {
            return None;
        }
        let params = if positional.is_empty() {
            QueryParameters::named(named)
        } else {
            QueryParameters::positional(positional)
        };
        let zones: Vec<_> = config["connectionProperties"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["key"] == "time_zone")
            .collect();
        if zones.len() > 1 || (config["__sessionId"].is_string() && zones.is_empty()) {
            return None;
        }
        let mut options = AnalyzeOptions::default()
            .with_query_parameters(params)
            .with_time_zone_offsets(std::sync::Arc::new(ZoneProvider));
        if let Some(property) = zones.first() {
            let zone = property["value"]
                .as_str()
                .filter(|z| crate::temporal::valid_time_zone(z))?;
            options = options.with_default_time_zone(bigquerysql::TimeZone::parse(zone)?);
        }
        let catalog = catalog::EngineCatalog {
            engine,
            db,
            project,
            dataset,
            session: config["__sessionId"].is_string(),
            tables: Default::default(),
        };
        let (sql, used_parameters) = on_parser_stack(|| {
            let analysis = bigquerysql::analyze_with(sql, &catalog, &options).ok()?;
            let column_overrides = match analysis.statement() {
                bigquerysql::resolved::Statement::Update(statement) => {
                    Lowerer::target_columns(&statement.table_scan)?
                }
                bigquerysql::resolved::Statement::Delete(statement) => {
                    Lowerer::target_columns(&statement.table_scan)?
                }
                bigquerysql::resolved::Statement::Merge(statement) => {
                    Lowerer::target_columns(&statement.table_scan)?
                }
                _ => Default::default(),
            };
            let lowerer = Lowerer {
                parameters,
                used_parameters: RefCell::new(Vec::new()),
                column_overrides,
            };
            let sql = lowerer.lower(&analysis)?;
            Some((sql, lowerer.used_parameters.into_inner()))
        })?;
        let values = used_parameters
            .iter()
            .map(|&index| &parameters[index])
            .map(|entry| types::parameter(&entry["parameterType"], &entry["parameterValue"]))
            .collect::<Result<Vec<_>>>();
        Some(values.map(|values| (sql, values)))
    }

    fn try_ctas(&self, sql: &str) -> Option<Result<(String, Vec<duckdb::types::Value>)>> {
        let Self {
            project,
            dataset,
            config,
            ..
        } = *self;
        if config["__sessionId"].is_string() {
            return None;
        }
        let tokens = crate::lex::tokens(sql, true);
        if !tokens.first()?.keyword("CREATE") {
            return None;
        }
        let target = crate::lex::ddl_table_target(&tokens, project, dataset)?;
        if target.replace || !tokens.get(target.end)?.keyword("AS") {
            return None;
        }
        let query = &sql[tokens[target.end].end..];
        if !matches!(
            googlesql::first_keyword(query)
                .to_ascii_uppercase()
                .as_str(),
            "SELECT" | "WITH" | "FROM"
        ) {
            return None;
        }
        let (p, d, t) = target.table;
        let condition = if target.conditional {
            "IF NOT EXISTS "
        } else {
            ""
        };
        self.try_prepare(query).map(|result| {
            result.map(|(query, values)| {
                (
                    format!(
                        "CREATE TABLE {condition}{} AS {query}",
                        googlesql::tbl(p, d, t)
                    ),
                    values,
                )
            })
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Route {
    Native,
    Legacy,
    Resolved,
}

pub(super) struct QueryPreparation {
    pub sql: String,
    pub values: Vec<duckdb::types::Value>,
    pub route: Route,
}

impl QueryPreparation {
    pub fn native(sql: &str) -> Self {
        Self {
            sql: sql.to_owned(),
            values: Vec::new(),
            route: Route::Native,
        }
    }
}

impl Binder<'_> {
    pub fn bind(&self, sql: &str) -> Result<(String, Vec<duckdb::types::Value>)> {
        let prepared = self.prepare(sql, true)?;
        Ok((prepared.sql, prepared.values))
    }

    pub fn prepare(&self, sql: &str, resolve: bool) -> Result<QueryPreparation> {
        let Self {
            engine,
            project,
            dataset,
            config,
            ..
        } = *self;
        if let Some(control) = &engine.cancellation {
            control.check()?;
        }
        let started = std::time::Instant::now();
        let prepared = if resolve {
            match googlesql::first_keyword(sql).to_ascii_uppercase().as_str() {
                "CREATE" => self.try_ctas(sql),
                "SELECT" | "WITH" | "FROM" | "INSERT" | "UPDATE" | "DELETE" | "MERGE"
                | "TRUNCATE" => self.try_prepare(sql),
                _ => None,
            }
        } else {
            None
        };
        if let Some(control) = &engine.cancellation {
            control.check()?;
        }
        tracing::trace!(
            frontend = if prepared.is_some() {
                "resolved"
            } else {
                "legacy"
            },
            elapsed_us = started.elapsed().as_micros() as u64,
            "query frontend"
        );
        if let Some(result) = prepared {
            let (sql, values) = result?;
            return Ok(QueryPreparation {
                sql,
                values,
                route: Route::Resolved,
            });
        }
        let (sql, values) = crate::bind_sql(project, dataset, sql, config)?;
        Ok(QueryPreparation {
            sql,
            values,
            route: Route::Legacy,
        })
    }
}

#[cfg(test)]
pub(super) fn try_prepare(
    engine: &Engine,
    project: &str,
    dataset: Option<&str>,
    sql: &str,
    config: &Value,
) -> Option<Result<(String, Vec<duckdb::types::Value>)>> {
    Binder {
        engine,
        db: None,
        project,
        dataset,
        config,
    }
    .try_prepare(sql)
}

#[cfg(test)]
pub(super) fn try_ctas(
    engine: &Engine,
    project: &str,
    dataset: Option<&str>,
    sql: &str,
    config: &Value,
) -> Option<Result<(String, Vec<duckdb::types::Value>)>> {
    Binder {
        engine,
        db: None,
        project,
        dataset,
        config,
    }
    .try_ctas(sql)
}

#[derive(Debug)]
struct ZoneProvider;
impl bigquerysql::TimeZoneOffsets for ZoneProvider {
    fn offset_at_instant(&self, zone: &str, seconds: i64) -> bigquerysql::ZoneOffset {
        use chrono::{Offset, TimeZone};
        let offset = zone
            .parse::<chrono_tz::Tz>()
            .ok()
            .zip(chrono::DateTime::from_timestamp(seconds, 0))
            .map(|(zone, time)| zone.offset_from_utc_datetime(&time.naive_utc()));
        offset.map_or(bigquerysql::ZoneOffset::NoSuchZone, |x| {
            bigquerysql::ZoneOffset::SecondsEastOfUtc(x.fix().local_minus_utc())
        })
    }
    fn pre_transition_offset_at_civil_second(
        &self,
        zone: &str,
        seconds: i64,
    ) -> bigquerysql::ZoneOffset {
        use chrono::{LocalResult, Offset, TimeZone};
        let offset = zone
            .parse::<chrono_tz::Tz>()
            .ok()
            .zip(chrono::DateTime::from_timestamp(seconds, 0))
            .and_then(|(zone, time)| {
                let civil = time.naive_utc();
                match zone.offset_from_local_datetime(&civil) {
                    LocalResult::Single(offset) | LocalResult::Ambiguous(offset, _) => Some(offset),
                    LocalResult::None => chrono_tz::GapInfo::new(&civil, &zone)
                        .and_then(|gap| gap.begin.map(|(_, offset)| offset)),
                }
            });
        offset.map_or(bigquerysql::ZoneOffset::NoSuchZone, |x| {
            bigquerysql::ZoneOffset::SecondsEastOfUtc(x.fix().local_minus_utc())
        })
    }
}
