use crate::AnonymousResult;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

type Key = (String, String, String);
pub(super) const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_VERSIONS: usize = 64;
pub(super) const MAX_ROWS: usize = 1024;
pub(super) const MAX_FIELDS: usize = 128;

pub(crate) struct Read {
    pub key: Key,
    pub clause: std::ops::Range<usize>,
    pub expression: std::ops::Range<usize>,
}

fn reads(
    statement: &bigquerysql::ast::Statement,
    sql: &str,
    project: &str,
    dataset: Option<&str>,
) -> crate::Result<Vec<Read>> {
    use bigquerysql::ast::visit::{Node, Visitable};
    statement
        .descendants()
        .filter_map(|node| match node {
            Node::TablePathExpression(table) => Some(table),
            _ => None,
        })
        .filter_map(|table| {
            let clause = table.for_system_time.as_ref()?;
            Some((|| {
                let path = table.base.span();
                let path_sql = path.text(sql);
                let tokens = crate::lex::tokens(path_sql, true);
                let ((p, d, t), end) = crate::lex::table_reference(&tokens, 0, project, dataset)
                    .filter(|(_, end)| *end == tokens.len())
                    .ok_or_else(|| {
                        crate::Error::InvalidQuery("invalid time travel table".into())
                    })?;
                let _ = end;
                let expression = clause.expr.span();
                Ok(Read {
                    key: (p.into(), d.into(), t.into()),
                    clause: clause.span.start..clause.span.end,
                    expression: expression.start..expression.end,
                })
            })())
        })
        .collect()
}

pub(crate) fn prepare(
    engine: &crate::Engine,
    sql: &str,
    project: &str,
    dataset: Option<&str>,
    config: &serde_json::Value,
) -> crate::Result<(String, Vec<crate::external::Source>, serde_json::Value)> {
    use crate::{Error, external::Source};
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let statement = crate::frontend::on_parser_stack(|| bigquerysql::parse(sql))
        .map_err(|_| Error::InvalidQuery("invalid time travel query".into()))?;
    let reads = reads(&statement, sql, project, dataset)?;
    if reads.is_empty() {
        return Err(Error::InvalidQuery("invalid time travel query".into()));
    }
    let params = config["queryParameters"].as_array();
    let positional = params.is_some_and(|params| {
        !params.is_empty() && params.iter().all(|p| p["name"].as_str().is_none())
    });
    let placeholders = crate::lex::tokens(sql, true)
        .into_iter()
        .filter(|t| t.keyword("?"))
        .map(|t| t.start)
        .collect::<Vec<_>>();
    let mut consumed = HashSet::new();
    use bigquerysql::ast::visit::{Node, Visitable};
    let mut sources = Vec::new();
    let mut times = HashMap::<Key, i64>::new();
    for read in &reads {
        let occurrences = statement
            .descendants()
            .filter_map(|node| match node {
                Node::TablePathExpression(table) => Some(table),
                _ => None,
            })
            .filter(|table| {
                let tokens = crate::lex::tokens(table.base.span().text(sql), true);
                crate::lex::table_reference(&tokens, 0, project, dataset).is_some_and(
                    |((p, d, t), end)| {
                        end == tokens.len()
                            && (p, d, t)
                                == (
                                    read.key.0.as_str(),
                                    read.key.1.as_str(),
                                    read.key.2.as_str(),
                                )
                    },
                )
            })
            .count();
        if occurrences != reads.iter().filter(|other| other.key == read.key).count() {
            return Err(Error::InvalidQuery(
                "all references to a time travel table must use the same timestamp".into(),
            ));
        }
        let expression = &sql[read.expression.clone()];
        if crate::lex::tokens(expression, true)
            .iter()
            .any(|token| token.keyword("SELECT") || token.keyword("WITH"))
        {
            return Err(Error::InvalidQuery(
                "subqueries in time travel timestamps are unsupported".into(),
            ));
        }
        let mut expression_config = config.clone();
        if positional {
            let selected = placeholders
                .iter()
                .enumerate()
                .filter(|(_, position)| read.expression.contains(position))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            let parameters = params.unwrap();
            let selected_params = selected
                .iter()
                .map(|&i| {
                    parameters
                        .get(i)
                        .cloned()
                        .ok_or_else(|| Error::InvalidQuery("missing positional parameter".into()))
                })
                .collect::<crate::Result<Vec<_>>>()?;
            consumed.extend(selected);
            expression_config["queryParameters"] = serde_json::json!(selected_params);
        }
        let value = engine.query(
            project,
            &format!("SELECT TYPEOF(v) AS __bq_type, UNIX_MICROS(CAST(v AS TIMESTAMP)) AS __bq_time FROM (SELECT {expression} AS v)"),
            &expression_config,
        )?;
        if !value
            .rows
            .first()
            .and_then(|row| row["__bq_type"].as_str())
            .is_some_and(|typ| typ == "STRING" || typ == "TIMESTAMP")
        {
            return Err(Error::InvalidQuery(
                "time travel expression must be TIMESTAMP or STRING".into(),
            ));
        }
        let micros = value
            .rows
            .first()
            .and_then(|row| row["__bq_time"].as_i64())
            .ok_or_else(|| Error::InvalidQuery("time travel timestamp must not be NULL".into()))?;
        let nanos = micros
            .checked_mul(1000)
            .ok_or_else(|| Error::InvalidQuery("time travel timestamp out of range".into()))?;
        if let Some(previous) = times.get(&read.key) {
            if *previous != nanos {
                return Err(Error::InvalidQuery(
                    "all references to a time travel table must use the same timestamp".into(),
                ));
            }
            continue;
        }
        times.insert(read.key.clone(), nanos);
        let snapshot = engine
            .history
            .lock()
            .map_err(|_| Error::Internal("history unavailable".into()))?
            .get_sql(&read.key.0, &read.key.1, &read.key.2, nanos)
            .ok_or_else(|| Error::InvalidQuery("historical table version is unavailable".into()))?;
        let fields = snapshot.schema["fields"]
            .as_array()
            .ok_or_else(|| Error::Internal("historical schema unavailable".into()))?
            .clone();
        let mut rows = Vec::new();
        for batch in &snapshot.batches {
            rows.extend(
                serde_json::from_slice::<Vec<serde_json::Value>>(&crate::encode_json_rows(batch)?)
                    .map_err(|_| Error::Internal("historical data unavailable".into()))?,
            );
        }
        sources.push(Source {
            physical: googlesql::tbl(&read.key.0, &read.key.1, &read.key.2),
            name: format!("__bq_history_{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            fields,
            rows,
        });
    }
    let mut rewritten = sql.to_owned();
    let mut clauses: Vec<_> = reads.into_iter().map(|read| read.clause).collect();
    clauses.sort_by_key(|range| range.start);
    for clause in clauses.into_iter().rev() {
        rewritten.replace_range(clause, "");
    }
    let mut rewritten_config = config.clone();
    if positional && !consumed.is_empty() {
        rewritten_config["queryParameters"] = serde_json::json!(
            params
                .unwrap()
                .iter()
                .enumerate()
                .filter(|(i, _)| !consumed.contains(i))
                .map(|(_, param)| param.clone())
                .collect::<Vec<_>>()
        );
    }
    Ok((rewritten, sources, rewritten_config))
}

#[derive(Clone)]
pub(crate) enum Scope {
    Track(Key),
    Table(Key),
    Dataset(String, String),
    All,
}
struct Version {
    start: i64,
    end: i64,
    data: Arc<AnonymousResult>,
    bytes: usize,
    storage_visible: bool,
}
#[derive(Default)]
pub(crate) struct History {
    tables: HashMap<Key, Vec<Version>>,
    active_all: usize,
    active_datasets: HashMap<(String, String), usize>,
    active_tables: HashMap<Key, usize>,
    tainted: HashSet<Key>,
    materialized: HashMap<Key, Option<(u64, Arc<AnonymousResult>)>>,
    generation: u64,
    active: usize,
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(i64::MAX as u128) as i64
}

pub(crate) fn capture(
    db: &duckdb::Connection,
    key: &(String, String, String),
    schema: &serde_json::Value,
) -> Option<Arc<AnonymousResult>> {
    if schema["fields"].as_array()?.len() > MAX_FIELDS {
        return None;
    }
    let mut stmt = db
        .prepare(&format!(
            "SELECT * FROM {} LIMIT {}",
            googlesql::tbl(&key.0, &key.1, &key.2),
            MAX_ROWS + 1
        ))
        .ok()?;
    let stream = stmt.stream_arrow([]).ok()?;
    let mut batches = Vec::new();
    let mut total_rows = 0usize;
    let mut bytes = 0usize;
    for batch in stream {
        let batch = batch.ok()?;
        total_rows = total_rows.saturating_add(batch.num_rows());
        bytes = bytes.saturating_add(batch.get_array_memory_size());
        if total_rows > MAX_ROWS || bytes > MAX_BYTES {
            return None;
        }
        batches.push(batch);
    }
    Some(Arc::new(AnonymousResult {
        schema: schema.clone(),
        batches,
        total_rows,
    }))
}
impl History {
    pub fn clear(&mut self) {
        self.tables.clear();
    }
    fn invalidate_scope(&mut self, scope: &Scope) {
        match scope {
            Scope::Track(_) => {}
            Scope::All => self.clear(),
            Scope::Table((p, d, t)) => self.invalidate(p, d, t),
            Scope::Dataset(p, d) => self
                .tables
                .retain(|(project, dataset, _), _| project != p || dataset != d),
        }
    }
    pub fn begin(&mut self, scope: &Scope) {
        self.generation = self.generation.wrapping_add(1);
        self.active += 1;
        self.invalidate_scope(scope);
        match scope {
            Scope::Track(key) | Scope::Table(key) => {
                if self.active_tables.contains_key(key) {
                    self.tainted.insert(key.clone());
                }
                *self.active_tables.entry(key.clone()).or_default() += 1
            }
            Scope::Dataset(p, d) => {
                self.tainted.extend(
                    self.active_tables
                        .keys()
                        .filter(|key| &key.0 == p && &key.1 == d)
                        .cloned(),
                );
                *self
                    .active_datasets
                    .entry((p.clone(), d.clone()))
                    .or_default() += 1
            }
            Scope::All => {
                self.tainted.extend(self.active_tables.keys().cloned());
                self.active_all += 1;
            }
        }
    }
    pub fn end(&mut self, scope: &Scope) {
        self.generation = self.generation.wrapping_add(1);
        self.active = self.active.saturating_sub(1);
        self.invalidate_scope(scope);
        match scope {
            Scope::Track(key) | Scope::Table(key) => {
                if let Some(count) = self.active_tables.get_mut(key) {
                    *count -= 1;
                    if *count == 0 {
                        self.active_tables.remove(key);
                        self.tainted.remove(key);
                    }
                }
            }
            Scope::Dataset(p, d) => {
                let key = (p.clone(), d.clone());
                if let Some(count) = self.active_datasets.get_mut(&key) {
                    *count -= 1;
                    if *count == 0 {
                        self.active_datasets.remove(&key);
                    }
                }
            }
            Scope::All => self.active_all = self.active_all.saturating_sub(1),
        }
    }
    pub(crate) fn materialized_generation(&self) -> Option<u64> {
        (self.active == 0).then_some(self.generation)
    }
    pub(crate) fn materialized_get(&self, key: &Key) -> Option<Arc<AnonymousResult>> {
        let generation = self.materialized_generation()?;
        self.materialized
            .get(key)?
            .as_ref()
            .filter(|(g, _)| *g == generation)
            .map(|(_, value)| value.clone())
    }
    pub(crate) fn materialized_known(&self, key: &Key) -> bool {
        self.materialized.contains_key(key)
    }
    pub(crate) fn materialized_register(&mut self, key: Key) {
        self.materialized.insert(key, None);
    }
    pub(crate) fn materialized_forget(&mut self, key: &Key) {
        self.materialized.remove(key);
    }
    pub(crate) fn materialized_forget_dataset(&mut self, p: &str, d: &str) {
        self.materialized
            .retain(|(project, dataset, _), _| project != p || dataset != d);
    }
    pub(crate) fn materialized_store(
        &mut self,
        key: Key,
        generation: u64,
        value: Arc<AnonymousResult>,
    ) -> bool {
        if self.materialized_generation() != Some(generation) {
            return false;
        }
        let bytes: usize = value
            .batches
            .iter()
            .map(|b| b.get_array_memory_size())
            .sum();
        let total: usize = self
            .materialized
            .values()
            .filter_map(Option::as_ref)
            .flat_map(|(_, v)| v.batches.iter())
            .map(|b| b.get_array_memory_size())
            .sum();
        if total.saturating_add(bytes) > MAX_BYTES {
            for value in self.materialized.values_mut() {
                *value = None;
            }
        }
        self.materialized.insert(key, Some((generation, value)));
        true
    }
    fn blocked(&self, key: &Key) -> bool {
        self.active_all != 0
            || self
                .active_datasets
                .contains_key(&(key.0.clone(), key.1.clone()))
    }
    pub fn invalidate(&mut self, p: &str, d: &str, t: &str) {
        self.tables.remove(&(p.into(), d.into(), t.into()));
    }
    pub fn invalidate_storage(&mut self, key: &Key) {
        if let Some(versions) = self.tables.get_mut(key) {
            for version in versions {
                version.storage_visible = false;
            }
        }
    }
    pub fn record(
        &mut self,
        key: Key,
        start: i64,
        end: i64,
        data: Arc<AnonymousResult>,
        storage_visible: bool,
    ) {
        if self.blocked(&key)
            || self.tainted.contains(&key)
            || self.active_tables.get(&key) != Some(&1)
        {
            self.tables.remove(&key);
            return;
        }
        let bytes = data
            .batches
            .iter()
            .map(|batch| batch.get_array_memory_size())
            .sum::<usize>();
        if data.total_rows > MAX_ROWS || bytes > MAX_BYTES {
            self.tables.remove(&key);
            return;
        }
        let versions = self.tables.entry(key.clone()).or_default();
        versions.push(Version {
            start,
            end,
            data,
            bytes,
            storage_visible,
        });
        while self
            .tables
            .values()
            .flatten()
            .map(|v| v.bytes)
            .sum::<usize>()
            > MAX_BYTES
            || self.tables.values().map(Vec::len).sum::<usize>() > MAX_VERSIONS
        {
            let Some(oldest) = self
                .tables
                .iter()
                .filter_map(|(key, versions)| versions.first().map(|v| (key.clone(), v.start)))
                .min_by_key(|(_, start)| *start)
                .map(|(key, _)| key)
            else {
                break;
            };
            let versions = self.tables.get_mut(&oldest).unwrap();
            versions.remove(0);
            if versions.is_empty() {
                self.tables.remove(&oldest);
            }
        }
    }
    pub fn get(&self, p: &str, d: &str, t: &str, at: i64) -> Option<Arc<AnonymousResult>> {
        self.get_inner(p, d, t, at, true)
    }
    pub fn get_sql(&self, p: &str, d: &str, t: &str, at: i64) -> Option<Arc<AnonymousResult>> {
        self.get_inner(p, d, t, at, false)
    }
    fn get_inner(
        &self,
        p: &str,
        d: &str,
        t: &str,
        at: i64,
        storage: bool,
    ) -> Option<Arc<AnonymousResult>> {
        let key = (p.into(), d.into(), t.into());
        if at > now() || self.blocked(&key) || self.active_tables.contains_key(&key) {
            return None;
        }
        let versions = self.tables.get(&key)?;
        if versions.iter().any(|v| at >= v.start && at < v.end) {
            return None;
        }
        versions
            .iter()
            .rev()
            .find(|v| v.end <= at && (!storage || v.storage_visible))
            .map(|v| v.data.clone())
    }
}

pub(crate) struct MutationGuard {
    pub history: Arc<std::sync::Mutex<History>>,
    pub scope: Scope,
}
impl Drop for MutationGuard {
    fn drop(&mut self) {
        if let Ok(mut history) = self.history.lock() {
            history.end(&self.scope);
        }
    }
}
