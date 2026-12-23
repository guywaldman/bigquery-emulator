use arrow_array::cast::AsArray;
mod aggregate;
mod array_path;
mod bignumeric;
mod bit_cast;
mod connection;
mod external;
mod external_arrow;
mod external_ddl;
mod frontend;
mod nested_dml;
mod record_dml;
pub use external_arrow::{external_arrow_batch, external_arrow_batch_with_precision};
pub use temporal::{format_pico_timestamp, parse_pico_timestamp};
mod catalog;
pub use catalog::validate_external_config;
mod bit_aggregate_bytes;
mod collation;
mod conditional_struct;
mod count_having;
mod ddl;
mod diagnostics;
mod distance;
mod dml_assert;
mod dml_returning;
mod generate_array;
#[cfg(feature = "geo")]
mod geo;
#[cfg(feature = "geo")]
mod geo_info;
mod graph;
mod graph_chain;
mod graph_pipeline;
mod graph_quantifier;
mod graph_query;
mod grouping_order;
mod hashes;
mod history;
mod hll;
mod interval_functions;
#[cfg(feature = "js")]
mod javascript;
mod jobs;
mod json_contains;
mod json_flatten;
mod json_interval;
mod json_mutation;
mod json_object;
mod json_query_lax;
mod json_schema;
mod kll;
mod kll_local;
mod lex;
mod materialized;
mod nested_order;
mod net;
mod numeric_functions;
mod partition;
mod plan_stats;
mod procedure;
mod regex_extract;
mod result_names;
mod rows;
mod script;
mod search_index;
mod stddev;
mod string_agg_bytes;
mod string_functions;
mod struct_eq;
mod temporal;
mod text_search;
mod type_names;
mod union_struct;
mod update_fields;
mod update_from;
pub use jobs::schema_from_arrow;
mod types;
mod wildcard;
mod window_diagnostic;
use arrow_array::{Array, ArrayRef, StringArray};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use duckdb::Connection;
use serde_json::{Value, json};
use std::{
    fmt,
    path::Path,
    sync::{Arc, Mutex, Weak},
};

pub mod ipc;

pub fn is_script_query(sql: &str) -> bool {
    script::is_script(sql)
}

pub fn script_statement_type(sql: &str) -> Option<&'static str> {
    script::statement_type(sql)
}

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Initialization(&'static str),
    Invalid(String),
    InvalidQuery(String),
    NotFound(String),
    Conflict(String),
    Precondition(String),
    Internal(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Initialization(s) => f.write_str(s),
            Self::Invalid(s)
            | Self::InvalidQuery(s)
            | Self::NotFound(s)
            | Self::Conflict(s)
            | Self::Precondition(s)
            | Self::Internal(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for Error {}
impl From<duckdb::Error> for Error {
    fn from(_e: duckdb::Error) -> Self {
        Self::Invalid("Invalid value or operation".into())
    }
}
type AnonymousResults = std::collections::HashMap<(String, String, String), Weak<AnonymousResult>>;

#[derive(Clone, Copy, PartialEq)]
enum QueryMode {
    GoogleSql,
    Native,
    DryRun,
}

type ExternalLoader = dyn Fn(&Value) -> Result<Vec<Value>> + Send + Sync;
/// Shared DuckDB-backed catalog and query engine.
#[derive(Clone)]
pub struct Engine {
    db: Arc<Mutex<connection::EngineConnection>>,
    anonymous_results: Arc<Mutex<AnonymousResults>>,
    history: Arc<Mutex<history::History>>,
    table_creations: Arc<[Mutex<()>; 64]>,
    sessions: Arc<Mutex<std::collections::HashMap<(String, String), Session>>>,
    partitions_present: Arc<std::sync::atomic::AtomicBool>,
    cancellation: Option<Arc<QueryCancellation>>,
    external_loader: Option<Arc<ExternalLoader>>,
    external_present: Arc<std::sync::atomic::AtomicBool>,
    materialized_present: Arc<std::sync::atomic::AtomicBool>,
}

#[derive(Default)]
pub struct QueryCancellation {
    cancelled: std::sync::atomic::AtomicBool,
    interrupts: Mutex<Vec<(u64, Arc<duckdb::InterruptHandle>)>>,
    next_registration: std::sync::atomic::AtomicU64,
}

impl QueryCancellation {
    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(handles) = self.interrupts.lock() {
            for (_, handle) in handles.iter() {
                handle.interrupt();
            }
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Invalid("Job execution was cancelled".into()))
        } else {
            Ok(())
        }
    }

    pub(crate) fn register(&self, db: &Connection) -> Result<InterruptRegistration<'_>> {
        let mut slot = self
            .interrupts
            .lock()
            .map_err(|_| Error::Internal("cancellation unavailable".into()))?;
        self.check()?;
        let id = self
            .next_registration
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        slot.push((id, db.interrupt_handle()));
        Ok(InterruptRegistration(self, id))
    }
}

pub(crate) struct InterruptRegistration<'a>(&'a QueryCancellation, u64);
impl Drop for InterruptRegistration<'_> {
    fn drop(&mut self) {
        if let Ok(mut handles) = self.0.interrupts.lock() {
            handles.retain(|(id, _)| *id != self.1);
        }
    }
}
struct Session {
    connection: Arc<Mutex<connection::EngineConnection>>,
    last_used: std::time::Instant,
}
struct PlanCapture {
    start_ms: u128,
    started: std::time::Instant,
    result: Option<Value>,
    attempted: bool,
}
/// Immutable result batches shared by REST pages and Storage Read sessions.
pub struct AnonymousResult {
    pub schema: Value,
    pub batches: Vec<arrow_array::RecordBatch>,
    pub total_rows: usize,
}
pub struct QueryResult {
    pub schema: Value,
    pub rows: Vec<Value>,
    pub total_rows: u64,
    pub dml_affected_rows: Option<u64>,
    pub script_jobs: Vec<Value>,
}
struct ParameterizedBigInsert {
    target: String,
    fields: Vec<Value>,
}
fn insert_projection(
    field: &Value,
    value: &str,
    repeated: bool,
    depth: usize,
    source: Option<&Value>,
) -> Result<String> {
    if depth > 32 {
        return Err(Error::Invalid("schema nesting limit exceeded".into()));
    }
    if repeated {
        let item = format!("__bq_element_{depth}");
        let projection = insert_projection(field, &item, false, depth + 1, source)?;
        return Ok(format!(
            "list_transform({value}, lambda {item}: {projection})"
        ));
    }
    if rows::is_bignumeric(field) {
        let cast = format!("bq_internal.big_cast({value}, false, false, false)");
        let converted = if let Some((_, _, scale)) = types::decimal_parameters(field)? {
            format!("bq_internal.round_big({cast}, {scale}, 'ROUND_HALF_AWAY_FROM_ZERO')")
        } else {
            cast
        };
        return Ok(format!(
            "CASE WHEN {value} IS NULL THEN NULL ELSE {converted} END"
        ));
    }
    if matches!(field["type"].as_str(), Some("RECORD" | "STRUCT")) {
        if source
            .is_some_and(|source| !matches!(source["type"].as_str(), Some("RECORD" | "STRUCT")))
        {
            let mut target = types::sql_type(field)?;
            if field["mode"] == "REPEATED" {
                target.truncate(target.len() - 2);
            }
            return Ok(format!(
                "CASE WHEN {value} IS NULL THEN CAST(NULL AS {target}) ELSE error('Invalid record value') END"
            ));
        }
        let fields = field["fields"]
            .as_array()
            .ok_or_else(|| Error::Invalid("invalid record schema".into()))?;
        let source_fields = source.and_then(|source| source["fields"].as_array());
        if source_fields.is_some_and(|source_fields| source_fields.len() != fields.len()) {
            return Err(Error::Invalid(
                "STRUCT field count does not match target".into(),
            ));
        }
        let parts = fields
            .iter()
            .enumerate()
            .map(|(index, child)| {
                let name = child["name"]
                    .as_str()
                    .ok_or_else(|| Error::Invalid("missing field name".into()))?;
                let source = format!("struct_extract_at({value}, {})", index + 1);
                let projection = insert_projection(
                    child,
                    &source,
                    child["mode"] == "REPEATED",
                    depth + 1,
                    source_fields.and_then(|fields| fields.get(index)),
                )?;
                Ok(format!("{} := {projection}", googlesql::ident(name)))
            })
            .collect::<Result<Vec<_>>>()?;
        let arity = if source.is_none() {
            format!(
                " WHEN len(struct_keys({value})) <> {} THEN error('STRUCT field count does not match target')",
                fields.len()
            )
        } else {
            String::new()
        };
        return Ok(format!(
            "CASE WHEN {value} IS NULL THEN NULL{arity} ELSE struct_pack({}) END",
            parts.join(", ")
        ));
    }
    Ok(value.to_owned())
}

fn coerce_insert_source(
    db: &Connection,
    source: &str,
    values: &[duckdb::types::Value],
    fields: &[Value],
) -> Result<Option<String>> {
    if !fields
        .iter()
        .any(|f| matches!(f["type"].as_str(), Some("RECORD" | "STRUCT")) || rows::is_bignumeric(f))
    {
        return Ok(None);
    }
    let mut stmt = db.prepare(&format!("SELECT * FROM ({source}\n) LIMIT 0"))?;
    let stream = stmt.stream_arrow(duckdb::params_from_iter(values.iter()))?;
    let schema = schema_from_arrow(&stream.get_schema());
    drop(stream);
    drop(stmt);
    let actual = schema["fields"]
        .as_array()
        .ok_or_else(|| Error::Invalid("Invalid INSERT source".into()))?;
    if actual.len() != fields.len() {
        return Err(Error::Invalid(
            "INSERT column count does not match source".into(),
        ));
    }
    let columns = (0..fields.len())
        .map(|i| format!("c{i}"))
        .collect::<Vec<_>>();
    let mut projection = Vec::with_capacity(fields.len());
    for ((field, actual), name) in fields.iter().zip(actual).zip(&columns) {
        projection.push(insert_projection(
            field,
            &format!("__bq_input.{name}"),
            field["mode"] == "REPEATED",
            0,
            Some(actual),
        )?);
    }
    Ok(Some(format!(
        "WITH __bq_insert_source AS MATERIALIZED ({source}\n) SELECT {} FROM __bq_insert_source AS __bq_input({})",
        projection.join(", "),
        columns.join(", ")
    )))
}
use googlesql::{ns, tbl};
pub fn table_sql(p: &str, d: &str, t: &str) -> Result<String> {
    Ok(format!("SELECT * FROM {}", tbl(p, d, t)))
}
pub fn cacheable_query(sql: &str) -> bool {
    let tokens = lex::tokens(sql, true);
    if !tokens
        .first()
        .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("SELECT"))
    {
        return false;
    }
    let mut depth = 0usize;
    let mut from_depths = std::collections::BTreeSet::new();
    for (i, token) in tokens.iter().enumerate() {
        let word = token.text.to_ascii_uppercase();
        if i > 0
            && !token.quoted
            && matches!(
                word.as_str(),
                "SELECT" | "JOIN" | "UNION" | "INTERSECT" | "EXCEPT"
            )
        {
            return false;
        }
        if !token.quoted
            && matches!(
                word.as_str(),
                "CURRENT_DATE"
                    | "CURRENT_TIME"
                    | "CURRENT_DATETIME"
                    | "CURRENT_TIMESTAMP"
                    | "CURRENT_USER"
                    | "SESSION_USER"
                    | "RAND"
                    | "GENERATE_UUID"
                    | "NEW_UUID"
                    | "ERROR"
            )
        {
            return false;
        }
        if !token.quoted && matches!(word.as_str(), "FROM" | "JOIN") {
            if !tokens
                .get(i + 1)
                .is_some_and(|next| !next.quoted && next.text.eq_ignore_ascii_case("UNNEST"))
                || !tokens.get(i + 2).is_some_and(|next| next.text == "(")
            {
                return false;
            }
            from_depths.insert(depth);
        }
        if !token.quoted
            && matches!(
                word.as_str(),
                "WHERE" | "GROUP" | "ORDER" | "HAVING" | "LIMIT" | "QUALIFY" | "UNION"
            )
            && from_depths.contains(&depth)
        {
            from_depths.remove(&depth);
        }
        if token.text == "," && from_depths.contains(&depth) {
            return false;
        }
        if token.text == ";" && i + 1 != tokens.len() {
            return false;
        }
        if token.text == "@" && tokens.get(i + 1).is_some_and(|t| t.text == "@") {
            return false;
        }
        if tokens.get(i + 1).is_some_and(|t| t.text == "(")
            && (token.quoted
                || i.checked_sub(1)
                    .and_then(|index| tokens.get(index))
                    .is_some_and(|t| t.text == ".")
                || !matches!(
                    word.as_str(),
                    "SELECT"
                        | "AS"
                        | "IN"
                        | "OVER"
                        | "UNNEST"
                        | "GENERATE_ARRAY"
                        | "GENERATE_DATE_ARRAY"
                        | "GENERATE_TIMESTAMP_ARRAY"
                        | "REPEAT"
                        | "LENGTH"
                        | "CONCAT"
                        | "SUBSTR"
                        | "SUBSTRING"
                        | "LOWER"
                        | "UPPER"
                        | "ABS"
                        | "CAST"
                        | "SAFE_CAST"
                        | "IF"
                        | "COALESCE"
                        | "NULLIF"
                        | "STRUCT"
                        | "ARRAY"
                        | "ARRAY_AGG"
                        | "SUM"
                        | "COUNT"
                        | "AVG"
                        | "MIN"
                        | "MAX"
                        | "MOD"
                        | "ROUND"
                        | "FLOOR"
                        | "CEIL"
                        | "CEILING"
                        | "TRUNC"
                        | "FORMAT"
                        | "TO_JSON_STRING"
                        | "ROW_NUMBER"
                        | "RANK"
                ))
        {
            return false;
        }
        match token.text.as_str() {
            "(" => depth += 1,
            ")" => {
                depth = depth.saturating_sub(1);
                from_depths.retain(|d| *d <= depth);
            }
            _ => {}
        }
    }
    true
}
impl Engine {
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let db = connection::EngineConnection::open(path)?;
        db.register_aggregates(|raw| unsafe {
            bit_aggregate_bytes::install(raw)?;
            count_having::install(raw)?;
            hll::install_aggregates(raw)?;
            string_agg_bytes::install(raw)?;
            stddev::install(raw)?;
            kll_local::install(raw)
        })?;
        // Builds with ICU inherit the host time zone. Minimal builds already use UTC.
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM duckdb_settings() WHERE name = 'TimeZone')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            db.execute_batch("SET GLOBAL TimeZone='UTC'")?;
        }
        db.execute_batch("SET enable_external_access=false; SET GLOBAL default_null_order='NULLS_FIRST_ON_ASC_LAST_ON_DESC'; SET lock_configuration=true; CREATE TABLE IF NOT EXISTS bq_datasets (project VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,name)); CREATE TABLE IF NOT EXISTS bq_routines (project VARCHAR, dataset VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,dataset,name)); CREATE TABLE IF NOT EXISTS bq_empty_tables (project VARCHAR, dataset VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,dataset,name))")?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS bq_property_graphs (project VARCHAR, dataset VARCHAR, name VARCHAR, definition VARCHAR, PRIMARY KEY(project,dataset,name))")?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS bq_search_index_options (project VARCHAR, dataset VARCHAR, table_name VARCHAR, index_name VARCHAR, resource VARCHAR, PRIMARY KEY(project,dataset,table_name,index_name))")?;
        let partitions_present = partition::initialize(&db)?;
        let materialized_tables = {
            let mut statement = db
                .prepare("SELECT comment FROM duckdb_views() WHERE comment LIKE 'bq-emulator:%'")?;
            let comments = statement.query_map([], |row| row.get::<_, String>(0))?;
            let mut tables = std::collections::HashSet::new();
            for comment in comments {
                if let Ok(value) =
                    serde_json::from_str::<Value>(comment?.trim_start_matches("bq-emulator:"))
                    && value["type"] == "MATERIALIZED_VIEW"
                    && let (Some(p), Some(d), Some(t)) = (
                        value["tableReference"]["projectId"].as_str(),
                        value["tableReference"]["datasetId"].as_str(),
                        value["tableReference"]["tableId"].as_str(),
                    )
                {
                    tables.insert((p.to_owned(), d.to_owned(), t.to_owned()));
                }
            }
            tables
        };
        let external_present: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM bq_empty_tables WHERE json_extract_string(resource, '$.type') = 'EXTERNAL')", [], |row| row.get(0))?;
        bignumeric::install(&db)?;
        numeric_functions::install(&db)?;
        distance::install(&db)?;
        regex_extract::install(&db)?;
        text_search::install(&db)?;
        hashes::install(&db)?;
        net::install(&db)?;
        bit_cast::install(&db)?;
        temporal::install(&db)?;
        interval_functions::install(&db)?;
        hll::install(&db)?;
        kll::install(&db)?;
        string_functions::install(&db)?;
        json_mutation::install(&db)?;
        json_object::install(&db)?;
        json_query_lax::install(&db)?;
        json_contains::install(&db)?;
        json_flatten::install(&db)?;
        type_names::install(&db)?;
        #[cfg(feature = "js")]
        javascript::install(&db)?;
        struct_eq::install(&db)?;
        db.execute_batch(include_str!("bignumeric.sql"))?;
        generate_array::install(&db)?;
        db.execute_batch(include_str!("operators.sql"))?;
        db.execute_batch(include_str!("map.sql"))?;
        db.execute_batch(include_str!("vector.sql"))?;
        db.execute_batch(include_str!("numeric_functions.sql"))?;
        db.execute_batch(include_str!("distance.sql"))?;
        db.execute_batch(include_str!("math.sql"))?;
        db.execute_batch(include_str!("json.sql"))?;
        db.execute_batch(include_str!("ranges.sql"))
            .map_err(|_| Error::Initialization("unable to initialize range functions"))?;
        db.execute_batch(include_str!("hop_tumble.sql"))?;
        db.execute_batch(include_str!("additional_temporal.sql"))?;
        #[cfg(feature = "geo")]
        geo::install(&db)?;
        #[cfg(not(feature = "geo"))]
        db.execute_batch("SET search_path='bq_internal,main'")?;
        let mut initial_history = history::History::default();
        for key in &materialized_tables {
            initial_history.materialized_register(key.clone());
        }
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
            anonymous_results: Arc::default(),
            history: Arc::new(Mutex::new(initial_history)),
            partitions_present: Arc::new(std::sync::atomic::AtomicBool::new(partitions_present)),
            cancellation: None,
            external_loader: None,
            external_present: Arc::new(std::sync::atomic::AtomicBool::new(external_present)),
            materialized_present: Arc::new(std::sync::atomic::AtomicBool::new(
                !materialized_tables.is_empty(),
            )),
            table_creations: Arc::new(std::array::from_fn(|_| Mutex::new(()))),
            sessions: Arc::new(Mutex::new(std::collections::HashMap::new())),
        })
    }
    pub fn with_external_loader(
        mut self,
        loader: impl Fn(&Value) -> Result<Vec<Value>> + Send + Sync + 'static,
    ) -> Self {
        self.external_loader = Some(Arc::new(loader));
        self
    }
    /// The job owns its snapshot. Eviction releases it without a second cache policy.
    pub fn register_anonymous(
        &self,
        project: &str,
        dataset: &str,
        table: &str,
        result: &Arc<AnonymousResult>,
    ) -> Result<()> {
        let mut results = self
            .anonymous_results
            .lock()
            .map_err(|_| Error::Internal("result registry unavailable".into()))?;
        results.retain(|_, result| result.strong_count() > 0);
        results.insert(
            (project.into(), dataset.into(), table.into()),
            Arc::downgrade(result),
        );
        Ok(())
    }
    pub fn anonymous(
        &self,
        project: &str,
        dataset: &str,
        table: &str,
    ) -> Result<Option<Arc<AnonymousResult>>> {
        let results = self
            .anonymous_results
            .lock()
            .map_err(|_| Error::Internal("result registry unavailable".into()))?;
        Ok(results
            .get(&(project.into(), dataset.into(), table.into()))
            .and_then(Weak::upgrade))
    }
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, connection::EngineConnection>> {
        self.db.lock().map_err(|e| Error::Internal(e.to_string()))
    }
    pub fn insert(&self, p: &str, d: &str, t: &str, rows: &[Value]) -> Result<()> {
        self.insert_iter(p, d, t, rows.iter())
    }
    pub fn insert_iter<'a>(
        &self,
        p: &str,
        d: &str,
        t: &str,
        rows: impl IntoIterator<Item = &'a Value>,
    ) -> Result<()> {
        if t.ends_with("$__PARTITIONS_SUMMARY__") {
            return Err(Error::Invalid("Partition summaries are read-only".into()));
        }
        let meta = self.get_table(p, d, t)?;
        if catalog::is_view(&meta) {
            return Err(Error::Invalid("Views are read-only".into()));
        }
        let fields = meta["schema"]["fields"].as_array().unwrap();
        let t = meta["tableReference"]["tableId"].as_str().unwrap_or(t);
        let key = (p.into(), d.into(), t.into());
        let _history_mutation =
            self.history_scope_inner(history::Scope::Table(key.clone()), true)?;
        let db = self.lock()?;
        let before_start = history::now();
        let before = history::capture(&db, &key, &meta["schema"]);
        let before_end = history::now();
        let result = transaction(&db, || Self::append_rows(&db, &ns(p, d), t, fields, rows));
        let after = result
            .as_ref()
            .ok()
            .and_then(|_| history::capture(&db, &key, &meta["schema"]));
        if let Ok(mut history) = self.history.lock() {
            if let (Some(before), Some(after)) = (before, after) {
                history.record(key.clone(), before_start, before_start, before, false);
                history.record(key, before_end, history::now(), after, false);
            } else {
                history.invalidate(p, d, t);
            }
        }
        result
    }
    pub fn validate_insert_rows(
        &self,
        p: &str,
        d: &str,
        t: &str,
        rows: &[Value],
    ) -> Result<Vec<Option<String>>> {
        let meta = self.get_table(p, d, t)?;
        let fields = meta["schema"]["fields"].as_array().unwrap();
        let db = self.lock()?;
        let mut errors = vec![None; rows.len()];
        let mut pending = if rows.len() > 1 {
            let middle = rows.len() / 2;
            vec![(middle, rows.len()), (0, middle)]
        } else {
            vec![(0, rows.len())]
        };
        let schema = ns(p, d);
        while let Some((start, end)) = pending.pop() {
            if start == end {
                continue;
            }
            db.execute_batch("BEGIN")?;
            let result = Self::append_rows(&db, &schema, t, fields, rows[start..end].iter());
            db.execute_batch("ROLLBACK")?;
            match result {
                Ok(()) => {}
                Err(Error::Invalid(message)) if end - start == 1 => errors[start] = Some(message),
                Err(Error::Invalid(_)) => {
                    let middle = start + (end - start) / 2;
                    pending.push((middle, end));
                    pending.push((start, middle));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(errors)
    }
    fn append_rows<'a>(
        db: &Connection,
        schema: &str,
        t: &str,
        fields: &[Value],
        rows: impl IntoIterator<Item = &'a Value>,
    ) -> Result<()> {
        let names: Vec<&str> = fields.iter().map(|f| f["name"].as_str().unwrap()).collect();
        let normalize = fields
            .iter()
            .any(|field| rows::needs_normalization(field, false));
        let bignumeric_fields: Vec<bool> = fields.iter().map(rows::has_bignumeric).collect();
        #[cfg(feature = "geo")]
        let geography = fields.iter().any(geo::contains_geography);
        #[cfg(not(feature = "geo"))]
        let geography = false;
        let mut appender = if schema.is_empty() {
            db.appender_to_catalog_and_db(t, "temp", "main")?
        } else {
            db.appender_to_db(t, schema)?
        };
        let mut rows = rows.into_iter();
        loop {
            let batch: Vec<&Value> = rows.by_ref().take(256).collect();
            if batch.is_empty() {
                break;
            }
            let normalized = if normalize || geography {
                let mut normalized: Vec<Value> = batch.iter().map(|row| (*row).clone()).collect();
                if normalize {
                    for row in &mut normalized {
                        rows::normalize_record(row, fields)?;
                    }
                }
                #[cfg(feature = "geo")]
                if geography {
                    geo::normalize_batch(db, fields, &mut normalized)?;
                }
                Some(normalized)
            } else {
                None
            };
            for (index, row) in batch.iter().enumerate() {
                let row = normalized.as_ref().map_or(*row, |rows| &rows[index]);
                rows::validate_record(row, fields, "")?;
                let vals: Vec<duckdb::types::Value> = names
                    .iter()
                    .zip(fields)
                    .zip(&bignumeric_fields)
                    .map(
                        |((n, field), has_bignumeric)| -> Result<duckdb::types::Value> {
                            let mut value = std::borrow::Cow::Borrowed(&row[*n]);
                            if *has_bignumeric && !value.is_null() {
                                rows::normalize_bignumeric(value.to_mut(), field)?;
                            }
                            Ok(match value.as_ref() {
                                Value::Null => duckdb::types::Value::Null,
                                Value::Object(object)
                                    if *has_bignumeric && rows::is_bignumeric(field) =>
                                {
                                    duckdb::types::Value::Struct(
                                        vec![(
                                            "__bq_bignumeric".into(),
                                            object["__bq_bignumeric"]
                                                .as_str()
                                                .unwrap()
                                                .to_owned()
                                                .into(),
                                        )]
                                        .into(),
                                    )
                                }
                                Value::Bool(x) => (*x).into(),
                                Value::Number(_) if field["type"] == "TIMESTAMP" => {
                                    duckdb::types::Value::Timestamp(
                                        duckdb::types::TimeUnit::Microsecond,
                                        rows::timestamp_micros(value.as_ref())?,
                                    )
                                }
                                Value::Number(x) => {
                                    if let Some(i) = x.as_i64() {
                                        i.into()
                                    } else {
                                        x.as_f64().unwrap().into()
                                    }
                                }
                                Value::String(x) if field["type"] == "BYTES" => {
                                    let text = if x.bytes().any(|b| b.is_ascii_whitespace()) {
                                        std::borrow::Cow::Owned(
                                            x.chars()
                                                .filter(|c| !c.is_ascii_whitespace())
                                                .collect::<String>(),
                                        )
                                    } else {
                                        std::borrow::Cow::Borrowed(x.as_str())
                                    };
                                    let decoder = base64::engine::GeneralPurpose::new(&base64::alphabet::STANDARD, base64::engine::GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true).with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent));
                                    duckdb::types::Value::Blob(
                                        decoder.decode(text.as_bytes()).map_err(|_| {
                                            Error::Invalid(format!(
                                                "Invalid base64 value for field {n}"
                                            ))
                                        })?,
                                    )
                                }
                                Value::String(_) if field["type"] == "TIMESTAMP" => {
                                    let micros = rows::timestamp_micros(value.as_ref())?;
                                    duckdb::types::Value::Timestamp(
                                        duckdb::types::TimeUnit::Microsecond,
                                        micros,
                                    )
                                }
                                Value::Object(object) if rows::is_pico_timestamp(field) => {
                                    let value = object["__bq_timestamp_picos"].as_str().and_then(|s| s.parse().ok()).ok_or_else(|| Error::Invalid("Invalid timestamp value".into()))?;
                                    duckdb::types::Value::Struct(vec![("__bq_timestamp_picos".into(), duckdb::types::Value::HugeInt(value))].into())
                                }
                                Value::String(x)
                                    if field["type"] == "INTERVAL" && x.starts_with('P') =>
                                {
                                    types::interval_parameter(x)?
                                }
                                Value::String(x) if field["type"] == "RANGE" => {
                                    let inner = x.strip_prefix('[').and_then(|s| s.strip_suffix(')'))
                                        .ok_or_else(|| Error::Invalid("Invalid range value".into()))?;
                                    let (start, end) = inner.split_once(',').ok_or_else(|| Error::Invalid("Invalid range value".into()))?;
                                    let endpoint = |s: &str| if s.trim().eq_ignore_ascii_case("UNBOUNDED") { Value::Null } else { serde_json::json!({"value": s.trim()}) };
                                    types::parameter(field, &serde_json::json!({"rangeValue":{"start":endpoint(start),"end":endpoint(end)}}))?
                                }
                                Value::String(x) => x.clone().into(),
                                x => x.to_string().into(),
                            })
                        },
                    )
                    .collect::<Result<_>>()?;
                let omitted_defaults = fields.iter().any(|field| {
                    field["defaultValueExpression"].is_string()
                        && row.get(field["name"].as_str().unwrap()).is_none()
                });
                if omitted_defaults
                    || fields.iter().zip(&vals).any(|(field, value)| {
                        field["type"] == "INTERVAL"
                            && matches!(value, duckdb::types::Value::Text(_))
                    })
                {
                    appender
                        .flush()
                        .map_err(|_| Error::Invalid("Invalid row value".into()))?;
                    let selected: Vec<_> = fields
                        .iter()
                        .zip(&vals)
                        .filter(|(field, _)| {
                            !field["defaultValueExpression"].is_string()
                                || row.get(field["name"].as_str().unwrap()).is_some()
                        })
                        .collect();
                    let placeholders = selected
                        .iter()
                        .map(|(field, value)| {
                            if field["type"] == "INTERVAL"
                                && matches!(value, duckdb::types::Value::Text(_))
                            {
                                "CAST(? AS INTERVAL)"
                            } else {
                                "?"
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    let target = format!("{}.{}", googlesql::ident(schema), googlesql::ident(t));
                    let sql = if selected.is_empty() {
                        format!("INSERT INTO {target} DEFAULT VALUES")
                    } else {
                        let columns = selected
                            .iter()
                            .map(|(field, _)| googlesql::ident(field["name"].as_str().unwrap()))
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("INSERT INTO {target} ({columns}) VALUES ({placeholders})")
                    };
                    db.execute(
                        &sql,
                        duckdb::params_from_iter(selected.iter().map(|(_, value)| *value)),
                    )
                    .map_err(|_| Error::Invalid("Invalid row value".into()))?;
                } else {
                    appender
                        .append_row(duckdb::appender_params_from_iter(vals.iter()))
                        .map_err(|_| Error::Invalid("Invalid row value".into()))?;
                }
            }
        }
        appender
            .flush()
            .map_err(|_| Error::Invalid("Invalid row value".into()))?;
        Ok(())
    }
    /// Streams Arrow batches, preserving the schema of empty result sets.
    pub fn stream(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
    ) -> Result<()> {
        self.stream_query(p, sql, config, None, consume)
    }
    fn stream_query(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        plan: Option<&mut PlanCapture>,
        consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
    ) -> Result<()> {
        self.with_translation_cancellation(|| {
            let returning = dml_returning::parse(sql);
            self.stream_mode(
                p,
                sql,
                config,
                (QueryMode::GoogleSql, returning.as_ref()),
                plan,
                consume,
            )
        })
    }
    pub fn stream_with_plan(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        start_ms: u128,
        started: std::time::Instant,
        consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
    ) -> Result<Option<Value>> {
        let mut capture = PlanCapture {
            start_ms,
            started,
            result: None,
            attempted: false,
        };
        self.stream_query(p, sql, config, Some(&mut capture), consume)?;
        if capture.attempted {
            Ok(capture.result)
        } else {
            Ok(self
                .estimate_query_plan(p, sql, config, start_ms, started)
                .ok())
        }
    }
    pub fn stream_native(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
    ) -> Result<()> {
        self.stream_mode(p, sql, config, (QueryMode::Native, None), None, consume)
    }
    /// Binds one query or DML statement without executing it.
    pub fn validate_query(&self, p: &str, sql: &str, config: &Value) -> Result<()> {
        let keyword = googlesql::first_keyword(sql);
        if !keyword.eq_ignore_ascii_case("SELECT")
            && !keyword.eq_ignore_ascii_case("WITH")
            && !googlesql::is_dml(sql)
        {
            return Err(Error::InvalidQuery(
                "Expected a query or DML statement".into(),
            ));
        }
        let returning = dml_returning::parse(sql);
        self.stream_mode(
            p,
            sql,
            config,
            (QueryMode::DryRun, returning.as_ref()),
            None,
            |_| Ok(()),
        )
    }
    pub fn describe_query(&self, p: &str, sql: &str, config: &Value) -> Result<(Value, u64)> {
        let (schema, plan, width) = self.describe_with_plan(p, sql, config)?;
        Ok((schema, plan_stats::scan_bytes(&plan, width)))
    }
    fn describe_with_plan(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
    ) -> Result<(Value, Value, u64)> {
        let default = config["defaultDataset"]["datasetId"].as_str();
        let project = config["defaultDataset"]["projectId"].as_str().unwrap_or(p);
        let graph_sql = self.rewrite_graph(project, default, sql)?;
        let source = graph_sql.as_deref().unwrap_or(sql);
        let frontend::QueryPreparation { sql, values, route } = (frontend::Binder {
            engine: self,
            db: None,
            project,
            dataset: default,
            config,
        })
        .prepare(source, graph_sql.is_none())?;
        self.describe_prepared(&sql, &values, route)
    }
    fn describe_prepared(
        &self,
        sql: &str,
        values: &[duckdb::types::Value],
        route: frontend::Route,
    ) -> Result<(Value, Value, u64)> {
        let db = self.lock()?.try_clone()?;
        #[cfg(feature = "geo")]
        geo::configure(&db)?;
        #[cfg(not(feature = "geo"))]
        db.execute_batch("SET search_path='bq_internal,main'")?;
        let legacy_sql;
        let sql = if route == frontend::Route::Resolved {
            sql
        } else {
            let expanded = wildcard::expand(&db, sql.to_owned())?;
            legacy_sql = self.prepare_query_sql(&db, expanded, values, false)?;
            &legacy_sql
        };
        let sql = sql.trim().trim_end_matches(';');
        let mut stmt = db.prepare(&format!("DESCRIBE {sql}"))?;
        let columns = stmt
            .query_map(duckdb::params_from_iter(values.iter()), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let fields: Vec<Value> = columns
            .iter()
            .map(|(name, typ)| {
                let typ = type_names::name(typ);
                json!({"name":name,"type":typ,"mode":"NULLABLE"})
            })
            .collect();
        let mut explain = db.prepare(&format!("EXPLAIN (FORMAT JSON) {sql}"))?;
        let plan: String =
            explain.query_row(duckdb::params_from_iter(values.iter()), |row| row.get(1))?;
        let plan: Value =
            serde_json::from_str(&plan).map_err(|e| Error::Internal(e.to_string()))?;
        let width: u64 = columns
            .iter()
            .map(|(_, typ)| match typ.as_str() {
                "BOOLEAN" | "TINYINT" | "UTINYINT" => 1,
                "SMALLINT" | "USMALLINT" => 2,
                "INTEGER" | "UINTEGER" | "FLOAT" | "DATE" => 4,
                "BIGINT"
                | "UBIGINT"
                | "DOUBLE"
                | "TIME"
                | "TIMESTAMP"
                | "TIMESTAMP WITH TIME ZONE" => 8,
                _ => 16,
            })
            .sum();
        Ok((json!({"fields":fields}), plan, width))
    }
    pub fn estimate_query_plan(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        start_ms: u128,
        started: std::time::Instant,
    ) -> Result<Value> {
        let description = self.describe_with_plan(p, sql, config)?;
        Ok(Self::estimate_description(description, start_ms, started))
    }
    fn estimate_description(
        (_, plan, width): (Value, Value, u64),
        start_ms: u128,
        started: std::time::Instant,
    ) -> Value {
        let duration = started.elapsed().as_micros().div_ceil(1000);
        let mut estimate =
            plan_stats::estimate(&plan, width, start_ms, start_ms.saturating_add(duration));
        estimate["elapsedMs"] = json!(duration.to_string());
        estimate
    }
    fn query_locations(&self, p: &str, sql: &str, config: &Value) -> Vec<String> {
        let default = config["defaultDataset"]["datasetId"].as_str();
        let project = config["defaultDataset"]["projectId"].as_str().unwrap_or(p);
        let tokens = lex::tokens(sql, true);
        tokens
            .iter()
            .enumerate()
            .filter_map(|(i, token)| {
                if token.quoted
                    || !(token.text.eq_ignore_ascii_case("FROM")
                        || token.text.eq_ignore_ascii_case("JOIN"))
                {
                    return None;
                }
                let ((p, d, _), _) = lex::table_reference(&tokens, i + 1, project, default)?;
                self.get_dataset(p, d)
                    .ok()?
                    .get("location")?
                    .as_str()
                    .map(str::to_owned)
            })
            .collect()
    }
    pub fn infer_query_location(&self, p: &str, sql: &str, config: &Value) -> Option<String> {
        let locations = self.query_locations(p, sql, config);
        let first = locations.first()?;
        locations
            .iter()
            .all(|location| location.eq_ignore_ascii_case(first))
            .then(|| first.clone())
    }
    pub fn validate_query_location(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        requested: &str,
    ) -> Result<()> {
        if self
            .query_locations(p, sql, config)
            .iter()
            .any(|location| !location.eq_ignore_ascii_case(requested))
        {
            return Err(Error::NotFound(format!(
                "Dataset not found in location {requested}"
            )));
        }
        Ok(())
    }
    fn history_scope(&self, scope: history::Scope) -> Result<history::MutationGuard> {
        self.history_scope_inner(scope, false)
    }
    fn history_scope_inner(
        &self,
        scope: history::Scope,
        track_sql: bool,
    ) -> Result<history::MutationGuard> {
        if self
            .partitions_present
            .load(std::sync::atomic::Ordering::Acquire)
            && !matches!(scope, history::Scope::Track(_))
        {
            let db = self.lock()?;
            match &scope {
                history::Scope::Track(_) => {}
                history::Scope::All => partition::invalidate(&db, None)?,
                history::Scope::Table((p, d, t)) => partition::invalidate(&db, Some((p, d, t)))?,
                history::Scope::Dataset(p, d) => partition::invalidate_dataset(&db, p, d)?,
            }
        }
        let scope = if track_sql {
            if let history::Scope::Table(key) = &scope {
                history::Scope::Track(key.clone())
            } else {
                scope
            }
        } else {
            scope
        };
        let mut history = self
            .history
            .lock()
            .map_err(|_| Error::Internal("history unavailable".into()))?;
        history.begin(&scope);
        if track_sql && let history::Scope::Track(key) = &scope {
            history.invalidate_storage(key);
        }
        drop(history);
        Ok(history::MutationGuard {
            history: self.history.clone(),
            scope,
        })
    }
    fn history_table_mutation(&self, p: &str, d: &str, t: &str) -> Result<history::MutationGuard> {
        self.history_scope(history::Scope::Table((p.into(), d.into(), t.into())))
    }

    fn table_creation_lock(
        &self,
        p: &str,
        d: &str,
        t: &str,
    ) -> Result<std::sync::MutexGuard<'_, ()>> {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        p.hash(&mut hash);
        d.hash(&mut hash);
        t.to_ascii_lowercase().hash(&mut hash);
        self.table_creations[hash.finish() as usize % self.table_creations.len()]
            .lock()
            .map_err(|_| Error::Internal("table creation lock unavailable".into()))
    }

    pub fn create_session(&self, project: &str, id: &str) -> Result<()> {
        let connection = self.lock()?.try_clone()?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| Error::Internal("session registry unavailable".into()))?;
        sessions.retain(|_, session| {
            session.last_used.elapsed() < std::time::Duration::from_secs(3600)
                || Arc::strong_count(&session.connection) > 1
        });
        if sessions.len() >= 128 {
            return Err(Error::Invalid("session limit reached".into()));
        }
        let key = (project.to_owned(), id.to_owned());
        if sessions.contains_key(&key) {
            return Err(Error::Conflict("session already exists".into()));
        }
        sessions.insert(
            key,
            Session {
                connection: Arc::new(Mutex::new(connection)),
                last_used: std::time::Instant::now(),
            },
        );
        Ok(())
    }

    pub fn delete_session(&self, project: &str, id: &str) -> Result<()> {
        self.sessions
            .lock()
            .map_err(|_| Error::Internal("session registry unavailable".into()))?
            .remove(&(project.to_owned(), id.to_owned()));
        Ok(())
    }

    fn session(&self, project: &str, id: &str) -> Result<Arc<Mutex<connection::EngineConnection>>> {
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| Error::Internal("session registry unavailable".into()))?;
        let key = (project.to_owned(), id.to_owned());
        let expired = sessions.get(&key).is_some_and(|s| {
            s.last_used.elapsed() >= std::time::Duration::from_secs(3600)
                && Arc::strong_count(&s.connection) == 1
        });
        if expired {
            sessions.remove(&key);
        }
        let session = sessions
            .get_mut(&key)
            .ok_or_else(|| Error::NotFound("Session not found".into()))?;
        session.last_used = std::time::Instant::now();
        Ok(session.connection.clone())
    }

    pub fn validate_session(&self, project: &str, id: &str) -> Result<()> {
        self.session(project, id).map(|_| ())
    }

    pub fn ingestion_partition_source(&self, p: &str, d: &str, t: &str) -> Result<String> {
        let db = self.lock()?;
        let (generation, epoch) = partition::spans(&db, p, d, t)?;
        let quote = |value: &str| format!("'{}'", value.replace('\'', "''"));
        let keys = format!(
            "s.project={} AND s.dataset={} AND s.table_name={}",
            quote(p),
            quote(d),
            quote(t)
        );
        let valid = format!(
            "COALESCE((SELECT valid AND generation={generation} AND epoch=CAST({} AS UUID) FROM bq_partition_state WHERE project={} AND dataset={} AND table_name={}),false)",
            quote(&epoch),
            quote(p),
            quote(d),
            quote(t)
        );
        let timestamp = format!(
            "CASE WHEN {valid} AND s.first_row IS NOT NULL THEN CAST(s.day AS TIMESTAMP) ELSE error('ingestion partition metadata unavailable') END"
        );
        Ok(format!(
            "SELECT * EXCLUDE (_PARTITIONTIME, _PARTITIONDATE) FROM (SELECT b.*, {timestamp} AS _PARTITIONTIME, CAST(({timestamp}) AS DATE) AS _PARTITIONDATE FROM {} AS b LEFT JOIN bq_partition_spans AS s ON {keys} AND b.rowid BETWEEN s.first_row AND s.last_row)",
            tbl(p, d, t)
        ))
    }

    pub fn uses_ingestion_partition(sql: &str) -> bool {
        lex::tokens(sql, true).iter().any(|token| {
            !token.quoted
                && (token.text.eq_ignore_ascii_case("_PARTITIONTIME")
                    || token.text.eq_ignore_ascii_case("_PARTITIONDATE"))
        })
    }

    pub fn historical_snapshot(
        &self,
        p: &str,
        d: &str,
        t: &str,
        nanos: i64,
    ) -> Result<Option<Arc<AnonymousResult>>> {
        Ok(self
            .history
            .lock()
            .map_err(|_| Error::Internal("history unavailable".into()))?
            .get(p, d, t, nanos))
    }

    fn parameterized_big_target(
        &self,
        project: &str,
        default: Option<&str>,
        sql: &str,
    ) -> Result<Option<ParameterizedBigInsert>> {
        let tokens = lex::tokens(sql, true);
        let keyword = |i: usize, word: &str| {
            tokens
                .get(i)
                .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
        };
        let index = if keyword(0, "INSERT") || keyword(0, "MERGE") {
            if keyword(1, "INTO") { 2 } else { 1 }
        } else if keyword(0, "UPDATE") {
            1
        } else {
            return Ok(None);
        };
        let Some(((p, d, t), _)) = lex::table_reference(&tokens, index, project, default) else {
            return Ok(None);
        };
        let db = self.lock()?;
        let possible = catalog::may_have_parameterized_big(&db, p, d, t)?;
        drop(db);
        if !possible {
            return Ok(None);
        }
        let table = match self.get_table(p, d, t) {
            Ok(table) => table,
            Err(Error::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let fields = table["schema"]["fields"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if !fields
            .iter()
            .any(|field| rows::is_bignumeric(field) && !field["precision"].is_null())
        {
            return Ok(None);
        }
        Ok(Some(ParameterizedBigInsert {
            target: tbl(p, d, t),
            fields,
        }))
    }

    fn rewrite_graph(
        &self,
        project: &str,
        default: Option<&str>,
        sql: &str,
    ) -> Result<Option<String>> {
        let has_graph = sql.as_bytes().windows(5).enumerate().any(|(i, w)| {
            let bytes = sql.as_bytes();
            let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
            w.eq_ignore_ascii_case(b"GRAPH")
                && (i == 0 || !ident(bytes[i - 1]))
                && (bytes.get(i + 5).is_none_or(|b| !ident(*b))
                    || bytes[i..]
                        .get(..11)
                        .is_some_and(|v| v.eq_ignore_ascii_case(b"GRAPH_TABLE")))
        });
        if !has_graph {
            return Ok(None);
        }
        let pipeline = graph_pipeline::rewrite(sql);
        let quantified = graph_quantifier::rewrite(pipeline.as_deref().unwrap_or(sql))?;
        let mut rewritten = quantified.or(pipeline);
        for _ in 0..16 {
            let Some(chain) = graph_chain::rewrite(rewritten.as_deref().unwrap_or(sql)) else {
                break;
            };
            rewritten = Some(chain);
        }
        for _ in 0..16 {
            let Some(graph) =
                graph_query::rewrite(self, project, default, rewritten.as_deref().unwrap_or(sql))?
            else {
                return Ok(rewritten);
            };
            rewritten = Some(graph);
        }
        if graph_query::rewrite(self, project, default, rewritten.as_deref().unwrap_or(sql))?
            .is_some()
        {
            return Err(Error::InvalidQuery(
                "Too many graph table expressions".into(),
            ));
        }
        Ok(rewritten)
    }

    fn prepare_query_sql(
        &self,
        db: &duckdb::Connection,
        mut prepared_sql: String,
        values: &[duckdb::types::Value],
        session: bool,
    ) -> Result<String> {
        if lex::has_lateral_array_subquery(&prepared_sql)
            && let Some(rewritten) = lex::retry_scalar_projection(&prepared_sql)
        {
            prepared_sql = rewritten;
        }
        if !session
            && let Some(rewritten) =
                nested_order::rewrite(db, &prepared_sql, self.cancellation.as_deref())?
        {
            prepared_sql = rewritten;
        }
        if let Some(rewritten) =
            union_struct::rewrite(db, &prepared_sql, values, self.cancellation.as_deref())?
        {
            prepared_sql = rewritten;
        }
        if let Some(rewritten) =
            conditional_struct::rewrite(db, &prepared_sql, values, self.cancellation.as_deref())?
        {
            prepared_sql = rewritten;
        }
        if let Some(rewritten) =
            array_path::rewrite(db, &prepared_sql, self.cancellation.as_deref())?
        {
            prepared_sql = rewritten;
        }
        if !values.is_empty()
            && let Some(rewritten) = lex::retry_correlated_generated_array(&prepared_sql)
        {
            let preflight = db
                .prepare(&format!("EXPLAIN {prepared_sql}"))
                .and_then(|mut stmt| {
                    stmt.query(duckdb::params_from_iter(values.iter()))
                        .map(|_| ())
                });
            if preflight
                .as_ref()
                .is_err_and(|e| lex::correlated_binding_error(&e.to_string()))
            {
                prepared_sql = rewritten;
            }
        }
        Ok(prepared_sql)
    }

    fn stream_mode(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        mode: (QueryMode, Option<&dml_returning::Clause>),
        plan: Option<&mut PlanCapture>,
        mut consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
    ) -> Result<()> {
        let (mode, returning) = mode;
        if let Some(control) = &self.cancellation {
            control.check()?;
        }
        let assertion = if mode != QueryMode::Native {
            dml_assert::parse(sql)?
        } else {
            None
        };
        let sql = assertion.as_ref().map_or(sql, |a| a.sql.as_str());
        let rewritten_returning = assertion.as_ref().and_then(|_| dml_returning::parse(sql));
        let returning = if assertion.is_some() {
            rewritten_returning.as_ref()
        } else {
            returning
        };
        let default = config
            .pointer("/defaultDataset/datasetId")
            .and_then(Value::as_str);
        let default_project = config
            .pointer("/defaultDataset/projectId")
            .and_then(Value::as_str)
            .unwrap_or(p);
        let time_travel = if mode == QueryMode::GoogleSql
            && sql
                .as_bytes()
                .windows(11)
                .any(|word| word.eq_ignore_ascii_case(b"SYSTEM_TIME"))
            && lex::tokens(sql, true)
                .windows(2)
                .any(|t| t[0].keyword("FOR") && t[1].keyword("SYSTEM_TIME"))
        {
            if !matches!(
                googlesql::first_keyword(sql).to_ascii_uppercase().as_str(),
                "SELECT" | "WITH" | "FROM"
            ) {
                return Err(Error::InvalidQuery(
                    "time travel is only supported in queries".into(),
                ));
            }
            Some(history::prepare(
                self,
                sql,
                default_project,
                default,
                config,
            )?)
        } else {
            None
        };
        let (history_sql, snapshots, history_config) = time_travel
            .map_or((None, Vec::new(), None), |(sql, sources, config)| {
                (Some(sql), sources, Some(config))
            });
        let config = history_config.as_ref().unwrap_or(config);
        let sql = history_sql.as_deref().unwrap_or(sql);
        let graph_sql = if mode != QueryMode::Native {
            self.rewrite_graph(default_project, default, sql)?
        } else {
            None
        };
        let sql = graph_sql.as_deref().unwrap_or(sql);
        if let Some(name) = assertion.as_ref().and_then(|a| a.parameter.as_deref()) {
            let parameter = config["queryParameters"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|parameter| parameter["name"].as_str() == Some(name));
            if parameter.is_some_and(|p| {
                !matches!(
                    p["parameterType"]["type"].as_str(),
                    Some("INT64" | "INTEGER")
                )
            }) {
                return Err(Error::InvalidQuery(
                    "ASSERT_ROWS_MODIFIED parameter must be INT64".into(),
                ));
            }
        }
        if let Some(a) = assertion.as_ref().filter(|a| a.expression.trim() == "?")
            && let Some(parameter) = a
                .positional_index
                .and_then(|i| config["queryParameters"].get(i))
            && !matches!(
                parameter["parameterType"]["type"].as_str(),
                Some("INT64" | "INTEGER")
            )
        {
            return Err(Error::InvalidQuery(
                "ASSERT_ROWS_MODIFIED parameter must be INT64".into(),
            ));
        }
        let keyword = googlesql::first_keyword(sql).to_ascii_uppercase();
        let mut external_sources = if mode == QueryMode::GoogleSql
            && self
                .external_present
                .load(std::sync::atomic::Ordering::Acquire)
        {
            external::fetch(self, default_project, default, sql)?
        } else {
            Vec::new()
        };
        let allow_materialized = snapshots.is_empty();
        external_sources.extend(snapshots);
        let required_sources = external_sources.len();
        if mode == QueryMode::GoogleSql
            && allow_materialized
            && self
                .materialized_present
                .load(std::sync::atomic::Ordering::Acquire)
        {
            external_sources.extend(materialized::sources(self, default_project, default, sql)?);
        }
        let big_target = if mode == QueryMode::GoogleSql
            && matches!(keyword.as_str(), "INSERT" | "UPDATE" | "MERGE")
        {
            self.parameterized_big_target(default_project, default, sql)?
        } else {
            None
        };
        if big_target.is_some() && keyword != "INSERT" {
            return Err(Error::Invalid(
                "UPDATE and MERGE on parameterized BIGNUMERIC are unsupported".into(),
            ));
        }
        let ddl_tokens = if mode == QueryMode::GoogleSql
            && matches!(keyword.as_str(), "CREATE" | "DROP" | "ALTER")
        {
            lex::tokens(sql, true)
        } else {
            Vec::new()
        };
        let search_index_cleanup = if keyword == "DROP" || keyword == "CREATE" {
            lex::ddl_table_target(&ddl_tokens, default_project, default)
                .filter(|target| keyword == "DROP" || target.replace)
                .map(|target| {
                    let (p, d, t) = target.table;
                    (p.to_owned(), d.to_owned(), t.to_owned())
                })
        } else {
            None
        };
        let _creation_guard = if keyword == "CREATE" {
            lex::ddl_table_target(&ddl_tokens, default_project, default)
                .map(|target| {
                    let (p, d, t) = target.table;
                    self.table_creation_lock(p, d, t)
                })
                .transpose()?
        } else {
            None
        };
        let mut history_target = None;
        let mut history_ctas = None;
        let _history_mutation = if mode == QueryMode::GoogleSql
            && (googlesql::is_dml(sql)
                || matches!(
                    keyword.as_str(),
                    "CREATE" | "DROP" | "ALTER" | "TRUNCATE" | "CHECKPOINT" | "VACUUM"
                )) {
            let tokens = lex::tokens(sql, true);
            let is = |index: usize, word: &str| tokens.get(index).is_some_and(|t| t.keyword(word));
            let mut index = match keyword.as_str() {
                "UPDATE" => Some(1),
                "INSERT" | "MERGE" if is(1, "INTO") => Some(2),
                "DELETE" if is(1, "FROM") => Some(2),
                "CREATE"
                    if is(1, "OR") && is(2, "REPLACE") && is(3, "EXTERNAL") && is(4, "TABLE") =>
                {
                    Some(5)
                }
                "CREATE" | "DROP" if is(1, "EXTERNAL") && is(2, "TABLE") => Some(3),
                "CREATE" if is(1, "OR") && is(2, "REPLACE") && is(3, "TABLE") => Some(4),
                "CREATE" | "DROP" | "ALTER" | "TRUNCATE" if is(1, "TABLE") => Some(2),
                _ => None,
            };
            if let Some(position) = index.as_mut()
                && is(*position, "IF")
            {
                *position += if is(*position + 1, "NOT") { 3 } else { 2 };
            }
            let scope = index
                .and_then(|index| lex::table_reference(&tokens, index, default_project, default))
                .map(|((p, d, t), _)| history::Scope::Table((p.into(), d.into(), t.into())))
                .unwrap_or(history::Scope::All);
            if googlesql::is_dml(sql)
                && config["__sessionId"].is_null()
                && let history::Scope::Table(key) = &scope
                && let Ok(table) = self.get_table(&key.0, &key.1, &key.2)
                && table["type"] == "TABLE"
            {
                history_target = Some((key.clone(), table["schema"].clone()));
            }
            if keyword == "CREATE"
                && config["__sessionId"].is_null()
                && let Some(target) = lex::ddl_table_target(&tokens, default_project, default)
                && tokens
                    .get(target.end)
                    .is_some_and(|token| token.keyword("AS"))
                && let history::Scope::Table(key) = &scope
            {
                history_ctas = Some(key.clone());
                if target.replace
                    && let Ok(table) = self.get_table(&key.0, &key.1, &key.2)
                    && table["type"] == "TABLE"
                {
                    history_target = Some((key.clone(), table["schema"].clone()));
                }
            }
            Some(
                self.history_scope_inner(
                    scope,
                    history_target.is_some() || history_ctas.is_some(),
                )?,
            )
        } else {
            None
        };
        if mode == QueryMode::GoogleSql && returning.is_some_and(|clause| clause.action_star()) {
            let tokens = lex::tokens(sql, true);
            let index = if keyword == "UPDATE" {
                1
            } else if tokens.get(1).is_some_and(|t| {
                t.text.eq_ignore_ascii_case("INTO") || t.text.eq_ignore_ascii_case("FROM")
            }) {
                2
            } else {
                1
            };
            let Some(((project, dataset, table), _)) =
                lex::table_reference(&tokens, index, default_project, default)
            else {
                return Err(Error::InvalidQuery(
                    "WITH ACTION requires a catalog table".into(),
                ));
            };
            let table = self.get_table(project, dataset, table)?;
            if table["schema"]["fields"].as_array().is_some_and(|fields| {
                fields.iter().any(|field| {
                    field["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case("ACTION"))
                })
            }) {
                return Err(Error::InvalidQuery(
                    "ACTION conflicts with returned column".into(),
                ));
            }
        }
        if keyword == "MERGE" && returning.is_some() {
            return Err(Error::InvalidQuery(
                "RETURNING for MERGE is unsupported".into(),
            ));
        }
        if big_target.is_some() && returning.is_some() {
            return Err(Error::InvalidQuery(
                "RETURNING with parameterized BIGNUMERIC INSERT is unsupported".into(),
            ));
        }
        let internal = mode == QueryMode::Native;
        if !ddl_tokens.is_empty()
            && search_index::execute(self, default_project, default, sql, &ddl_tokens)?
        {
            return Ok(());
        }
        if mode == QueryMode::GoogleSql
            && !ddl_tokens.is_empty()
            && ddl::execute(
                self,
                default_project,
                default,
                sql,
                config,
                &ddl_tokens,
                None,
            )?
        {
            if let Some(key) = &history_ctas
                && let Ok(mut history) = self.history.lock()
            {
                history.invalidate(&key.0, &key.1, &key.2);
            }
            return Ok(());
        }
        let location = config["location"].as_str().unwrap_or("US").to_owned();
        let binder = frontend::Binder {
            engine: self,
            db: None,
            project: default_project,
            dataset: default,
            config,
        };
        let assertion_value = assertion
            .as_ref()
            .map(|a| {
                let mut assertion_config = config.clone();
                if let Some(index) = a.positional_index {
                    let parameter = config["queryParameters"]
                        .get(index)
                        .cloned()
                        .ok_or_else(|| Error::Invalid("missing positional parameter".into()))?;
                    assertion_config["queryParameters"] = json!([parameter]);
                }
                (frontend::Binder {
                    config: &assertion_config,
                    ..binder
                })
                .bind(&format!("SELECT CAST(({}) AS INT64)", a.expression))
            })
            .transpose()?;
        let returning_transaction = mode == QueryMode::GoogleSql && returning.is_some();
        let original_sql = sql.to_owned();
        let direct_geography = if !internal
            && sql
                .trim_start()
                .get(..6)
                .is_some_and(|word| word.eq_ignore_ascii_case("SELECT"))
        {
            let tokens = lex::tokens(sql, true);
            if tokens.len() >= 4
                && tokens[0].text.eq_ignore_ascii_case("SELECT")
                && tokens[1].text == "*"
                && tokens[2].text.eq_ignore_ascii_case("FROM")
            {
                if let Some(((p, d, t), next)) =
                    lex::table_reference(&tokens, 3, default_project, default)
                {
                    let tail = &tokens[next..];
                    let direct = tail.is_empty()
                        || (tail.len() >= 3
                            && tail[0].text.eq_ignore_ascii_case("ORDER")
                            && tail[1].text.eq_ignore_ascii_case("BY")
                            && !tail.iter().any(|t| t.text.eq_ignore_ascii_case("JOIN")));
                    if direct {
                        let db = self.lock()?;
                        catalog::geography_fields(&db, p, d, t)?
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        tracing::trace!(stage = "translation", "query stage");
        let session_id = config["__sessionId"].as_str();
        let temp_ctas = if session_id.is_some() {
            let tokens = lex::tokens(sql, true);
            let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| t.keyword(word));
            if is(0, "CREATE")
                && (is(1, "TEMP") || is(1, "TEMPORARY"))
                && is(2, "TABLE")
                && tokens.get(4).is_some_and(|t| t.text == "(")
            {
                if let Some(close) =
                    lex::closing_parenthesis(&tokens, 4).filter(|i| is(i + 1, "AS"))
                {
                    if tokens
                        .iter()
                        .enumerate()
                        .any(|(i, t)| !t.quoted && t.text == ";" && i + 1 != tokens.len())
                    {
                        return Err(Error::InvalidQuery("Expected a single statement".into()));
                    }
                    let name = &tokens[3].text;
                    let (create, create_values) = bind_sql(
                        default_project,
                        None,
                        &sql[..tokens[close + 1].start],
                        config,
                    )?;
                    let (query, query_values) = binder.bind(&sql[tokens[close + 1].end..])?;
                    Some((
                        create,
                        create_values,
                        format!("INSERT INTO {} {query}", googlesql::ident(name)),
                        query_values,
                    ))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let frontend::QueryPreparation { sql, values, route } = if internal {
            frontend::QueryPreparation::native(sql)
        } else {
            let nested = if keyword == "UPDATE" && returning.is_none() {
                nested_dml::rewrite(self, default_project, default, sql)?
            } else {
                None
            };
            let source = nested.as_deref().unwrap_or(sql);
            let rewritten_returning = returning.map(|clause| clause.rewrite(source, &keyword));
            let source = rewritten_returning.as_deref().unwrap_or(source);
            let marked = if matches!(keyword.as_str(), "UPDATE" | "MERGE") {
                record_dml::mark(self, default_project, default, source)?
            } else {
                None
            };
            let source = marked.as_ref().map_or(source, |(sql, _, _)| sql.as_str());
            let frontend::QueryPreparation {
                sql: mut translated,
                values,
                route,
            } = binder.prepare(
                source,
                assertion.is_none()
                    && graph_sql.is_none()
                    && returning.is_none()
                    && big_target.is_none()
                    && history_sql.is_none()
                    && marked.is_none(),
            )?;
            if let Some((_, prefix, fields)) = &marked {
                translated = record_dml::lower(&translated, prefix, fields)?;
            }
            let rewritten = if keyword == "UPDATE" && route == frontend::Route::Legacy {
                let numbered = if translated.contains('?') {
                    let mut numbered = translated.clone();
                    let placeholders: Vec<_> = lex::tokens(&translated, false)
                        .into_iter()
                        .filter(|t| !t.quoted && t.text == "?")
                        .collect();
                    for (i, token) in placeholders.iter().enumerate().rev() {
                        numbered.replace_range(token.start..token.end, &format!("${}", i + 1));
                    }
                    Some(numbered)
                } else {
                    None
                };
                update_fields::rewrite(
                    self,
                    default_project,
                    default,
                    sql,
                    numbered.as_deref().unwrap_or(&translated),
                    config,
                )?
            } else {
                None
            };
            let sql = rewritten.unwrap_or(translated);
            let sql = if keyword == "UPDATE" && route == frontend::Route::Legacy {
                update_from::rewrite(&sql)?.unwrap_or(sql)
            } else {
                sql
            };
            frontend::QueryPreparation { sql, values, route }
        };
        let sql = if external_sources.is_empty() {
            sql
        } else {
            match external::rewrite(&sql, &external_sources) {
                Ok(rewritten) => rewritten,
                Err(_) if external_sources.len() > required_sources => {
                    external_sources.truncate(required_sources);
                    if external_sources.is_empty() {
                        sql
                    } else {
                        external::rewrite(&sql, &external_sources)?
                    }
                }
                Err(error) => return Err(error),
            }
        };
        if let Some(control) = &self.cancellation {
            control.check()?;
        }
        let session = config["__sessionId"]
            .as_str()
            .map(|id| self.session(p, id))
            .transpose()?;
        if big_target.is_some() && session.is_some() {
            return Err(Error::Invalid(
                "parameterized BIGNUMERIC INSERT in sessions is unsupported".into(),
            ));
        }
        let owned = if session.is_none() {
            Some(self.lock()?.try_clone()?)
        } else {
            None
        };
        if mode == QueryMode::DryRun
            && sql.contains(';')
            && lex::tokens(&sql, false)
                .windows(2)
                .any(|w| !w[0].quoted && w[0].text == ";")
        {
            return Err(Error::InvalidQuery("Expected a single statement".into()));
        }
        let large_with = sql.len() > 1024
            && sql
                .as_bytes()
                .windows(4)
                .any(|w| w.eq_ignore_ascii_case(b"WITH"));
        let mut depth = 0usize;
        let deep = sql.bytes().any(|c| {
            if c == b'(' {
                depth += 1;
            } else if c == b')' {
                depth = depth.saturating_sub(1);
            }
            depth > 64
        });
        let history_target_after = history_target
            .as_ref()
            .map(|(key, _)| key.clone())
            .or_else(|| history_ctas.clone());
        let execute = move || -> Result<()> {
            tracing::trace!(stage = "execution", "query stage");
            let guard = session
                .as_ref()
                .map(|connection| {
                    connection
                        .lock()
                        .map_err(|_| Error::Internal("session unavailable".into()))
                })
                .transpose()?;
            let db = guard
                .as_deref()
                .or(owned.as_ref())
                .ok_or_else(|| Error::Internal("connection unavailable".into()))?;
            let _interrupt = self
                .cancellation
                .as_ref()
                .map(|c| c.register(db))
                .transpose()?;
            #[cfg(feature = "geo")]
            geo::configure(db)?;
            #[cfg(not(feature = "geo"))]
            db.execute_batch("SET search_path='bq_internal,main'")?;
            let _external = external::Temporary::create(db, &external_sources)?;
            let before = history_target.as_ref().map(|(key, schema)| {
                let start = history::now();
                let snapshot = history::capture(db, key, schema);
                (start, history::now(), snapshot)
            });
            let ctas_start = history_ctas.as_ref().map(|_| history::now());
            if let Some((create, create_values, insert, insert_values)) = temp_ctas {
                db.execute_batch("BEGIN TRANSACTION")?;
                let result = (|| -> Result<()> {
                    db.execute(&create, duckdb::params_from_iter(create_values.iter()))?;
                    db.execute(&insert, duckdb::params_from_iter(insert_values.iter()))?;
                    db.execute_batch("COMMIT")?;
                    Ok(())
                })();
                if result.is_err() {
                    let _ = db.execute_batch("ROLLBACK");
                }
                result?;
                return Ok(());
            }
            let mut prepared_sql = if route == frontend::Route::Resolved {
                sql
            } else {
                wildcard::expand(db, sql)?
            };
            let special_insert = big_target.is_some();
            if let Some(target) = big_target {
                prepared_sql = prepare_big_insert(db, prepared_sql, &values, target)?;
            }
            if route == frontend::Route::Legacy {
                prepared_sql =
                    self.prepare_query_sql(db, prepared_sql, &values, session.is_some())?;
            }
            if mode == QueryMode::GoogleSql
                && keyword == "INSERT"
                && !special_insert
                && let Some(rewritten) = prepare_record_insert(db, &prepared_sql, &values)?
            {
                prepared_sql = rewritten;
            }
            let query_error = |error| {
                diagnostics::query(
                    error,
                    Some(&original_sql),
                    default_project,
                    default,
                    &location,
                )
            };
            let mut stmt = if route == frontend::Route::Legacy {
                prepare_legacy_statement(
                    db,
                    &mut prepared_sql,
                    self.cancellation.as_deref(),
                    &query_error,
                )?
            } else {
                db.prepare(&prepared_sql).map_err(&query_error)?
            };
            if mode == QueryMode::DryRun {
                return Ok(());
            }
            let expected_count = if let Some((query, params)) = assertion_value {
                let count: Option<i64> = db
                    .query_row(&query, duckdb::params_from_iter(params.iter()), |row| {
                        row.get(0)
                    })
                    .map_err(&query_error)?;
                Some(count.ok_or_else(|| {
                    Error::InvalidQuery("ASSERT_ROWS_MODIFIED must have a non-NULL argument".into())
                })?)
            } else {
                None
            };
            let returning_transaction =
                if (returning_transaction && session.is_none()) || expected_count.is_some() {
                    Some(dml_returning::Transaction::begin(db)?)
                } else {
                    None
                };
            let json_types: Vec<_> = (0..stmt.column_count())
                .map(|index| stmt.column_logical_type(index))
                .collect();
            let batches = stmt
                .stream_arrow(duckdb::params_from_iter(values.iter()))
                .map_err(|e| {
                    window_diagnostic::error(&e, &original_sql, config)
                        .unwrap_or_else(|| query_error(e))
                })?;
            let original_schema = batches.get_schema();
            let schema = if (!internal || json_types.iter().any(json_schema::contains))
                && json_types.len() == original_schema.fields().len()
            {
                let names = if internal {
                    original_schema
                        .fields()
                        .iter()
                        .map(|f| f.name().clone())
                        .collect()
                } else {
                    result_names::names(&original_schema, &original_sql)
                };
                let fields: Vec<_> = original_schema
                    .fields()
                    .iter()
                    .zip(&json_types)
                    .zip(names)
                    .map(|((field, typ), name)| {
                        let mut field = json_schema::annotate(field, typ).with_name(name);
                        if direct_geography
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(field.name()))
                        {
                            let mut metadata = field.metadata().clone();
                            metadata.insert("bq.logical_type", "GEOGRAPHY");
                            field = field.with_metadata(metadata);
                        }
                        field
                    })
                    .collect();
                std::sync::Arc::new(arrow_schema::Schema::new_with_metadata(
                    fields,
                    original_schema.metadata().clone(),
                ))
            } else {
                original_schema
            };

            #[cfg(feature = "geo")]
            let mut conversion_db = None;
            let mut any = false;
            let mut asserted_batches = Vec::new();
            let mut asserted_size = 0usize;
            for batch in batches {
                any = true;
                let batch = batch.map_err(|e| {
                    window_diagnostic::error(&e, &original_sql, config)
                        .unwrap_or_else(|| query_error(e))
                })?;
                let batch = if batch.schema() != schema {
                    let columns = batch
                        .columns()
                        .iter()
                        .zip(schema.fields())
                        .map(|(array, field)| -> Result<arrow_array::ArrayRef> {
                            if array.data_type() == field.data_type() {
                                return Ok(array.clone());
                            }
                            json_schema::retype(array, field.data_type())
                        })
                        .collect::<Result<Vec<_>>>()?;
                    arrow_array::RecordBatch::try_new(schema.clone(), columns)
                        .map_err(|e| Error::Internal(e.to_string()))?
                } else {
                    batch
                };
                #[cfg(feature = "geo")]
                let batch = {
                    if let Some(control) = &self.cancellation {
                        control.check()?;
                    }
                    let batch = geo::result_batch(
                        db,
                        &mut conversion_db,
                        self.cancellation.as_deref(),
                        batch,
                    )?;
                    if let Some(control) = &self.cancellation {
                        control.check()?;
                    }
                    batch
                };
                if expected_count.is_some() {
                    asserted_size = asserted_size.saturating_add(batch.get_array_memory_size());
                    if asserted_size > 64 * 1024 * 1024 {
                        return Err(Error::Invalid("asserted DML result exceeds 64 MiB".into()));
                    }
                    asserted_batches.push(batch);
                } else {
                    consume(batch)?;
                }
            }
            if !any {
                let batch = arrow_array::RecordBatch::new_empty(schema);
                #[cfg(feature = "geo")]
                let batch =
                    geo::result_batch(db, &mut conversion_db, self.cancellation.as_deref(), batch)?;
                if expected_count.is_some() {
                    asserted_batches.push(batch);
                } else {
                    consume(batch)?;
                }
            }
            drop(stmt);
            if let Some(expected) = expected_count {
                let actual = if returning.is_some() {
                    asserted_batches
                        .iter()
                        .map(|batch| batch.num_rows() as i64)
                        .sum()
                } else {
                    let [batch] = asserted_batches.as_slice() else {
                        return Err(Error::Internal("invalid DML row count".into()));
                    };
                    batch
                        .column(0)
                        .as_any()
                        .downcast_ref::<arrow_array::Int64Array>()
                        .filter(|a| a.len() == 1 && !a.is_null(0))
                        .map(|a| a.value(0))
                        .ok_or_else(|| Error::Internal("invalid DML row count".into()))?
                };
                if expected != actual {
                    return Err(Error::InvalidQuery(format!(
                        "ASSERT_ROWS_MODIFIED expected {expected} rows modified, but found {actual}"
                    )));
                }
                for batch in asserted_batches {
                    consume(batch)?;
                }
            }
            if let Some(transaction) = returning_transaction {
                if let Some(control) = &self.cancellation {
                    control.check()?;
                }
                transaction.commit()?;
            }
            if let Some((p, d, t)) = &search_index_cleanup {
                db.execute("DELETE FROM bq_search_index_options WHERE project=? AND dataset=? AND table_name=?", duckdb::params![p,d,t])?;
            }
            if let (Some((key, schema)), Some((before_start, before_end, prior))) =
                (&history_target, before)
            {
                let post = if history_ctas.is_some() {
                    self.get_table(&key.0, &key.1, &key.2)
                        .ok()
                        .and_then(|table| history::capture(db, key, &table["schema"]))
                } else {
                    history::capture(db, key, schema)
                };
                let end = history::now();
                if let Ok(mut history) = self.history.lock() {
                    if let (Some(prior), Some(post)) = (prior, post) {
                        history.record(key.clone(), before_start, before_start, prior, false);
                        history.record(key.clone(), before_end, end, post, false);
                    } else {
                        history.invalidate(&key.0, &key.1, &key.2);
                    }
                }
            }
            if history_target.is_none()
                && let (Some(key), Some(start)) = (&history_ctas, ctas_start)
            {
                let snapshot = self
                    .get_table(&key.0, &key.1, &key.2)
                    .ok()
                    .and_then(|table| history::capture(db, key, &table["schema"]));
                if let Ok(mut history) = self.history.lock() {
                    if let Some(snapshot) = snapshot {
                        history.record(key.clone(), start, history::now(), snapshot, false);
                    } else {
                        history.invalidate(&key.0, &key.1, &key.2);
                    }
                }
            }
            if route == frontend::Route::Resolved
                && let Some(plan) = plan
            {
                plan.attempted = true;
                plan.result = self
                    .describe_prepared(&prepared_sql, &values, route)
                    .ok()
                    .map(|description| {
                        Self::estimate_description(description, plan.start_ms, plan.started)
                    });
            }
            Ok(())
        };
        let result = if large_with || deep {
            let span = tracing::Span::current();
            let cancellation = self.cancellation.clone();
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let _guard = span.enter();
                        if let Some(control) = cancellation {
                            googlesql::with_cancellation(
                                Arc::new(move || control.is_cancelled()),
                                execute,
                            )
                        } else {
                            execute()
                        }
                    })
                    .map_err(|e| Error::Internal(e.to_string()))?
                    .join()
                    .map_err(|_| Error::Internal("query worker panicked".into()))?
            })
        } else {
            execute()
        };
        if result.is_err()
            && let Some(key) = &history_target_after
            && let Ok(mut history) = self.history.lock()
        {
            history.invalidate(&key.0, &key.1, &key.2);
        }
        if let Some(id) = session_id
            && let Ok(mut sessions) = self.sessions.lock()
            && let Some(session) = sessions.get_mut(&(p.to_owned(), id.to_owned()))
        {
            session.last_used = std::time::Instant::now();
        }
        result
    }
    pub fn with_cancellation(&self, control: Arc<QueryCancellation>) -> Self {
        let mut engine = self.clone();
        engine.cancellation = Some(control);
        engine
    }
    pub fn query(&self, p: &str, sql: &str, config: &Value) -> Result<QueryResult> {
        self.with_translation_cancellation(|| {
            if script::is_script(sql) {
                googlesql::with_session_time_zone(|| script::execute(self, p, sql, config))
            } else {
                self.query_mode(p, sql, config, QueryMode::GoogleSql)
            }
        })
    }
    fn with_translation_cancellation<T>(&self, execute: impl FnOnce() -> T) -> T {
        if let Some(control) = &self.cancellation {
            let control = control.clone();
            googlesql::with_cancellation(Arc::new(move || control.is_cancelled()), execute)
        } else {
            execute()
        }
    }
    fn query_mode(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        mode: QueryMode,
    ) -> Result<QueryResult> {
        let mut rows = Vec::new();
        let mut schema = None;
        let mut bytes = 0usize;
        let returning = if mode == QueryMode::Native {
            None
        } else {
            dml_returning::parse(sql)
        };
        self.stream_mode(p, sql, config, (mode, returning.as_ref()), None, |batch| {
            if schema.is_none() {
                schema = Some(schema_from_arrow(&batch.schema()));
            }
            let encoded = encode_json_rows(&batch)?;
            bytes = bytes.saturating_add(encoded.len());
            if bytes > 10 * 1024 * 1024 {
                return Err(Error::Invalid(
                    "query result exceeds 10 MiB; use an export for large results".into(),
                ));
            }
            let mut batch_rows: Vec<Value> =
                serde_json::from_slice(&encoded).map_err(|e| Error::Internal(e.to_string()))?;
            rows.append(&mut batch_rows);
            Ok(())
        })?;
        let dml_affected_rows = if googlesql::is_dml(sql) && returning.is_some() {
            Some(rows.len() as u64)
        } else if googlesql::is_dml(sql) {
            let count = rows
                .first()
                .and_then(|row| row.get("Count"))
                .and_then(Value::as_u64)
                .ok_or_else(|| Error::Internal("missing DML row count".into()))?;
            rows.clear();
            schema = Some(json!({"fields":[]}));
            Some(count)
        } else {
            None
        };
        let total_rows = rows.len() as u64;
        Ok(QueryResult {
            schema: schema.unwrap_or_else(|| json!({"fields":[]})),
            rows,
            total_rows,
            dml_affected_rows,
            script_jobs: Vec::new(),
        })
    }
    pub fn read_table(
        &self,
        p: &str,
        d: &str,
        t: &str,
        offset: u64,
        limit: usize,
    ) -> Result<QueryResult> {
        if let Some(base) = t.strip_suffix("$__PARTITIONS_SUMMARY__") {
            return self.read_partition_summary(p, d, base, offset, limit);
        }
        let metadata = self.get_table(p, d, t)?;
        if metadata["type"] == "EXTERNAL" {
            return Err(Error::Invalid(
                "External table reads are not supported".into(),
            ));
        }
        if metadata["schema"]["fields"]
            .as_array()
            .is_some_and(Vec::is_empty)
        {
            return Ok(QueryResult {
                schema: metadata["schema"].clone(),
                rows: Vec::new(),
                total_rows: 0,
                dml_affected_rows: None,
                script_jobs: Vec::new(),
            });
        }
        let count = self.query_mode(
            p,
            &format!("SELECT count(*) AS n FROM {}", tbl(p, d, t)),
            &json!({}),
            QueryMode::Native,
        )?;
        let total = count.rows[0]["n"]
            .as_u64()
            .ok_or_else(|| Error::Internal("invalid row count".into()))?;
        let fields = metadata["schema"]["fields"]
            .as_array()
            .ok_or_else(|| Error::Internal("missing table schema".into()))?;
        let projection = fields.iter().map(|field| {
            let name = googlesql::ident(field["name"].as_str().unwrap_or(""));
            if field["type"] != "INTERVAL" || field["mode"] == "REPEATED" { return name; }
            let part = |unit: &str| format!("extract({unit} from {name})");
            let (year, month, day, hour, minute, micros) = (part("year"), part("month"), part("day"), part("hour"), part("minute"), part("microsecond"));
            format!("CASE WHEN {name} IS NULL THEN NULL ELSE printf('%s%d-%d %d %s%d:%d:%s', CASE WHEN {year}<0 OR {month}<0 THEN '-' ELSE '' END, abs({year}), abs({month}), {day}, CASE WHEN {hour}<0 OR {minute}<0 OR {micros}<0 THEN '-' ELSE '' END, abs({hour}), abs({minute}), rtrim(rtrim(printf('%.6f', abs({micros}) / 1000000.0), '0'), '.')) END AS {name}")
        }).collect::<Vec<_>>().join(", ");
        let mut result = self.query_mode(
            p,
            &format!(
                "SELECT {projection} FROM {} LIMIT {} OFFSET {}",
                tbl(p, d, t),
                limit,
                offset
            ),
            &json!({}),
            QueryMode::Native,
        )?;
        result.total_rows = total;
        result.schema = metadata["schema"].clone();
        Ok(result)
    }
}

fn prepare_record_values(
    sql: &str,
    tokens: &[lex::Token],
    start: usize,
    fields: &[Value],
) -> Result<String> {
    let invalid = || Error::Invalid("Invalid INSERT values".into());
    fn contains_bignumeric(field: &Value) -> bool {
        rows::is_bignumeric(field)
            || field["fields"]
                .as_array()
                .is_some_and(|f| f.iter().any(contains_bignumeric))
    }
    if fields.is_empty() {
        return Err(invalid());
    }
    let mut output = Vec::new();
    let mut index = start + 1;
    loop {
        if !tokens.get(index).is_some_and(|t| t.keyword("(")) {
            return Err(invalid());
        }
        let close = lex::closing_parenthesis(tokens, index).ok_or_else(invalid)?;
        let mut expression_start = tokens[index].end;
        let mut nesting = Vec::new();
        let mut row = Vec::new();
        for token in &tokens[index + 1..=close] {
            if token.quoted {
                continue;
            }
            match token.text.as_str() {
                "(" | "[" | "{" => nesting.push(token.text.as_str()),
                ")" if token.start == tokens[close].start && nesting.is_empty() => {}
                ")" | "]" | "}" => {
                    let expected = match token.text.as_str() {
                        ")" => "(",
                        "]" => "[",
                        _ => "{",
                    };
                    if nesting.pop() != Some(expected) {
                        return Err(invalid());
                    }
                }
                _ => {}
            }
            if (token.keyword(",") && nesting.is_empty()) || token.start == tokens[close].start {
                let expr = sql[expression_start..token.start].trim();
                let field = fields.get(row.len()).ok_or_else(invalid)?;
                if expr.is_empty() {
                    return Err(invalid());
                }
                let mut expression_tokens = tokens
                    .iter()
                    .filter(|t| t.start >= expression_start && t.end <= token.start);
                let default = expression_tokens
                    .next()
                    .is_some_and(|t| t.keyword("DEFAULT"))
                    && expression_tokens.next().is_none();
                let value = if default {
                    format!("{expr}\n")
                } else if contains_bignumeric(field) {
                    let projection = insert_projection(
                        field,
                        "__bq_value",
                        field["mode"] == "REPEATED",
                        0,
                        None,
                    )?;
                    format!(
                        "list_extract(list_transform([({expr}\n)], lambda __bq_value: {projection}), 1)"
                    )
                } else if matches!(field["type"].as_str(), Some("RECORD" | "STRUCT")) {
                    record_dml::positional_expression(field, expr)?
                } else {
                    format!("{expr}\n")
                };
                row.push(value);
                expression_start = token.end;
            }
        }
        if !nesting.is_empty() || row.len() != fields.len() {
            return Err(invalid());
        }
        output.push(format!("({})", row.join(", ")));
        index = close + 1;
        if tokens.get(index).is_some_and(|t| t.keyword(",")) {
            index += 1;
            continue;
        }
        if tokens.get(index).is_some_and(|t| t.keyword(";")) {
            index += 1;
        }
        if index != tokens.len() {
            return Err(invalid());
        }
        break;
    }
    Ok(output.join(", "))
}

fn prepare_big_insert(
    db: &duckdb::Connection,
    prepared_sql: String,
    values: &[duckdb::types::Value],
    target: ParameterizedBigInsert,
) -> Result<String> {
    let tokens = lex::tokens(&prepared_sql, true);
    let insert = tokens
        .iter()
        .position(|t| !t.quoted && t.text.eq_ignore_ascii_case("INSERT"))
        .ok_or_else(|| Error::Invalid("Unsupported parameterized BIGNUMERIC INSERT".into()))?;
    let target_index = insert
        + if tokens
            .get(insert + 1)
            .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case("INTO"))
        {
            2
        } else {
            1
        };
    let start = tokens
        .get(target_index)
        .ok_or_else(|| Error::Invalid("Unsupported parameterized BIGNUMERIC INSERT target".into()))?
        .start;
    if !prepared_sql[start..].starts_with(&target.target) {
        return Err(Error::Invalid(
            "Unsupported parameterized BIGNUMERIC INSERT target".into(),
        ));
    }
    let end_of_target = start + target.target.len();
    let mut next = tokens
        .iter()
        .position(|token| token.start >= end_of_target)
        .ok_or_else(|| Error::Invalid("Missing INSERT source".into()))?;
    let mut fields = Vec::new();
    if tokens.get(next).is_some_and(|token| token.text == "(") {
        next += 1;
        loop {
            let token = tokens
                .get(next)
                .ok_or_else(|| Error::Invalid("Invalid INSERT columns".into()))?;
            let field = target
                .fields
                .iter()
                .find(|field| {
                    field["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(&token.text))
                })
                .ok_or_else(|| Error::Invalid("Unknown INSERT column".into()))?;
            if fields
                .iter()
                .any(|existing: &&Value| existing["name"] == field["name"])
            {
                return Err(Error::Invalid("Duplicate INSERT column".into()));
            }
            fields.push(field);
            next += 1;
            if tokens.get(next).is_some_and(|token| token.text == ")") {
                next += 1;
                break;
            }
            if !tokens.get(next).is_some_and(|token| token.text == ",") {
                return Err(Error::Invalid("Invalid INSERT columns".into()));
            }
            next += 1;
        }
    } else {
        fields.extend(target.fields.iter());
    }
    let source_start = tokens
        .get(next)
        .ok_or_else(|| Error::Invalid("Missing INSERT source".into()))?
        .start;
    let source_end = tokens
        .last()
        .filter(|token| !token.quoted && token.text == ";")
        .map_or(prepared_sql.len(), |token| token.start);
    let source = prepared_sql[source_start..source_end].trim();
    let selected_fields = fields
        .iter()
        .map(|field| (*field).clone())
        .collect::<Vec<_>>();
    if tokens[next].keyword("VALUES")
        && selected_fields
            .iter()
            .any(|f| matches!(f["type"].as_str(), Some("RECORD" | "STRUCT")))
    {
        let rows = prepare_record_values(&prepared_sql, &tokens, next, &selected_fields)?;
        let columns = selected_fields
            .iter()
            .map(|field| {
                field["name"]
                    .as_str()
                    .map(googlesql::ident)
                    .ok_or_else(|| Error::Invalid("missing field name".into()))
            })
            .collect::<Result<Vec<_>>>()?;
        return Ok(format!(
            "INSERT INTO {} ({}) VALUES {rows}",
            target.target,
            columns.join(", ")
        ));
    }
    let source = if tokens[next].text.eq_ignore_ascii_case("VALUES") {
        format!("SELECT * FROM ({source}\n)")
    } else {
        source.to_owned()
    };
    let source = coerce_insert_source(db, &source, values, &selected_fields)?.unwrap_or(source);
    let columns = selected_fields
        .iter()
        .map(|field| {
            field["name"]
                .as_str()
                .map(googlesql::ident)
                .ok_or_else(|| Error::Invalid("missing field name".into()))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(format!(
        "INSERT INTO {} ({}) {source}",
        target.target,
        columns.join(", ")
    ))
}

fn prepare_record_insert(
    db: &Connection,
    sql: &str,
    values: &[duckdb::types::Value],
) -> Result<Option<String>> {
    let tokens = lex::tokens(sql, true);
    if !tokens.first().is_some_and(|t| t.keyword("INSERT")) {
        return Ok(None);
    }
    let start = if tokens.get(1).is_some_and(|t| t.keyword("INTO")) {
        2
    } else {
        1
    };
    let Some(first) = tokens.get(start) else {
        return Ok(None);
    };
    let mut end = start + 1;
    while tokens.get(end).is_some_and(|t| t.text == ".") && tokens.get(end + 1).is_some() {
        end += 2;
    }
    let mut source_index = end;
    if tokens.get(source_index).is_some_and(|t| t.text == "(") {
        source_index += 1;
        while tokens.get(source_index).is_some_and(|t| t.text != ")") {
            source_index += 1;
        }
        source_index += 1;
    }
    if tokens
        .get(source_index)
        .is_some_and(|t| t.keyword("VALUES"))
        && tokens[source_index + 1..].iter().all(|t| {
            let raw = &sql[t.start..t.end];
            (!t.quoted
                && (matches!(t.text.as_str(), "(" | ")" | "," | "+" | "-" | ";")
                    || t.text.parse::<f64>().is_ok()
                    || t.keyword("NULL")
                    || t.keyword("TRUE")
                    || t.keyword("FALSE")))
                || raw.starts_with('\'')
        })
    {
        return Ok(None);
    }
    let target = &sql[first.start..tokens[end - 1].end];
    let mut stmt = db.prepare(&format!("SELECT * FROM {target} LIMIT 0"))?;
    let stream = stmt.stream_arrow([])?;
    let schema = schema_from_arrow(&stream.get_schema());
    drop(stream);
    drop(stmt);
    let fields = schema["fields"].as_array().cloned().unwrap_or_default();
    if !fields
        .iter()
        .any(|f| matches!(f["type"].as_str(), Some("RECORD" | "STRUCT")))
    {
        return Ok(None);
    }
    Ok(Some(prepare_big_insert(
        db,
        sql.to_owned(),
        values,
        ParameterizedBigInsert {
            target: target.to_owned(),
            fields,
        },
    )?))
}

fn prepare_legacy_statement<'a>(
    db: &'a Connection,
    prepared_sql: &mut String,
    cancellation: Option<&QueryCancellation>,
    query_error: &impl Fn(duckdb::Error) -> Error,
) -> Result<duckdb::Statement<'a>> {
    let candidate_stmt = if prepared_sql.contains("STRUCT(")
        && let Some(candidate) = lex::retry_unnest_struct_fields(prepared_sql)
    {
        match db.prepare(&candidate) {
            Ok(stmt) => {
                *prepared_sql = candidate;
                Some(stmt)
            }
            Err(error)
                if error
                    .to_string()
                    .contains("UNNEST() can only be applied to lists, structs and NULL") =>
            {
                None
            }
            Err(error) => {
                return Err(query_error(error));
            }
        }
    } else {
        None
    };
    let mut stmt = if let Some(stmt) = candidate_stmt {
        stmt
    } else {
        let mut initial = db.prepare(prepared_sql);
        if initial.is_err()
            && let Some(rewritten) = array_path::rewrite_implicit(db, prepared_sql, cancellation)?
            && let Ok(stmt) = db.prepare(&rewritten)
        {
            *prepared_sql = rewritten;
            initial = Ok(stmt);
        }
        match initial {
            Err(error)
                if (error
                    .to_string()
                    .contains("has multiple overloads that match")
                    || error
                        .to_string()
                        .starts_with("Binder Error: Referenced column ")) =>
            {
                let referenced_column = error
                    .to_string()
                    .starts_with("Binder Error: Referenced column ");
                if let Some(candidate) = lex::retry_unnest_struct_fields(prepared_sql) {
                    match db.prepare(&candidate) {
                        Ok(stmt) => {
                            *prepared_sql = candidate;
                            stmt
                        }
                        Err(retry_error) => {
                            return Err(query_error(if referenced_column {
                                retry_error
                            } else {
                                error
                            }));
                        }
                    }
                } else {
                    return Err(query_error(error));
                }
            }
            Err(error) if lex::correlated_binding_error(&error.to_string()) => {
                *prepared_sql = lex::retry_correlated_binding(prepared_sql).ok_or(error)?;
                db.prepare(prepared_sql).map_err(query_error)?
            }
            Err(error)
                if error.to_string().contains("(STRUCT(")
                    && !error.to_string().contains("__bq_map") =>
            {
                *prepared_sql = lex::struct_subscripts(db, prepared_sql).ok_or(error)?;
                db.prepare(prepared_sql).map_err(query_error)?
            }
            result => result.map_err(query_error)?,
        }
    };
    if let Some(ordered) = grouping_order::rewrite(prepared_sql, &stmt)
        .or_else(|| lex::bignumeric_order(prepared_sql, &stmt))
    {
        drop(stmt);
        stmt = db.prepare(&ordered).map_err(query_error)?;
    }
    Ok(stmt)
}

fn bind_sql(
    project: &str,
    default: Option<&str>,
    sql: &str,
    config: &Value,
) -> Result<(String, Vec<duckdb::types::Value>)> {
    let configured = config["queryParameters"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut named = std::collections::HashMap::with_capacity(configured.len());
    for entry in configured {
        if let Some(name) = entry["name"].as_str()
            && named.insert(name, entry).is_some()
        {
            return Err(Error::Invalid(format!("duplicate parameter {name}")));
        }
    }
    let lookup = |parameter: &googlesql::Parameter| match parameter {
        googlesql::Parameter::Named(name) => named.get(name.as_str()).copied(),
        googlesql::Parameter::Positional(index) => configured.get(*index),
    };
    let translate = || {
        googlesql::translate_typed(project, default, sql, &|parameter| {
            lookup(parameter)
                .map(|entry| types::parameter_sql_type(&entry["parameterType"], 0))
                .transpose()
        })
    };
    let zones: Vec<_> = config["connectionProperties"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|property| property["key"] == "time_zone")
        .collect();
    if zones.len() > 1 {
        return Err(Error::Invalid("duplicate time_zone property".into()));
    }
    let (sql, params) = if let Some(property) = zones.first() {
        let zone = property["value"]
            .as_str()
            .filter(|zone| temporal::valid_time_zone(zone))
            .ok_or_else(|| Error::Invalid("Invalid time zone".into()))?;
        googlesql::with_time_zone(zone, translate)
    } else if config["__sessionId"].is_string() {
        googlesql::with_session_time_zone(translate)
    } else {
        translate()
    }
    .map_err(|e| Error::InvalidQuery(e.into()))?;
    let values = params
        .iter()
        .map(|parameter| {
            let entry = lookup(parameter).ok_or_else(|| {
                Error::Invalid(match parameter {
                    googlesql::Parameter::Named(name) => format!("missing parameter {name}"),
                    googlesql::Parameter::Positional(_) => "missing positional parameter".into(),
                })
            })?;
            types::parameter(&entry["parameterType"], &entry["parameterValue"])
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((sql, values))
}

fn transaction(db: &Connection, operation: impl FnOnce() -> Result<()>) -> Result<()> {
    db.execute_batch("BEGIN")?;
    let result = operation();
    if result.is_ok() {
        db.execute_batch("COMMIT")?;
    } else {
        db.execute_batch("ROLLBACK")?;
    }
    result
}

/// Preserve decimal precision and non-finite floating-point values in JSON.
pub fn json_rows_writer() -> arrow_json::ArrayWriter<Vec<u8>> {
    json_writer_builder(JsonEncoder::Rows).build(Vec::new())
}
pub fn json_load_writer() -> arrow_json::ArrayWriter<Vec<u8>> {
    json_writer_builder(JsonEncoder::Load).build(Vec::new())
}

pub fn write_json_export_batch<W: std::io::Write>(
    writer: W,
    batch: &arrow_array::RecordBatch,
) -> Result<()> {
    // Arrow wraps the batch in a root struct, which can resemble the BIGNUMERIC marker.
    let mode = if is_bignumeric_type(batch.schema().fields()) {
        JsonEncoder::Load
    } else {
        JsonEncoder::Export
    };
    let mut writer =
        json_writer_builder(mode).build::<_, arrow_json::writer::LineDelimited>(writer);
    writer
        .write(batch)
        .and_then(|_| writer.finish())
        .map_err(|e| Error::Internal(e.to_string()))
}

fn is_pico_timestamp_type(fields: &arrow_schema::Fields) -> bool {
    fields.len() == 1
        && fields[0].name() == "__bq_timestamp_picos"
        && fields[0].data_type() == &arrow_schema::DataType::Decimal128(38, 0)
}

pub fn is_bignumeric_type(fields: &arrow_schema::Fields) -> bool {
    use arrow_schema::DataType;
    fields.len() == 1
        && fields[0].name() == "__bq_bignumeric"
        && matches!(
            fields[0].data_type(),
            DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
        )
}

use json_encoder::{JsonEncoder, json_writer_builder};

mod json_encoder {
    use super::*;
    #[derive(Debug)]
    pub(super) enum JsonEncoder {
        Rows,
        Load,
        Export,
    }
    use arrow_json::writer::{
        Encoder, EncoderFactory, EncoderOptions, NullableEncoder, make_encoder,
    };
    use arrow_schema::{ArrowError, DataType, FieldRef};

    struct Float<'a>(&'a arrow_array::Float64Array, NullableEncoder<'a>);
    impl Encoder for Float<'_> {
        fn encode(&mut self, idx: usize, out: &mut Vec<u8>) {
            let value = self.0.value(idx);
            if value.is_finite() {
                self.1.encode(idx, out);
            } else if value.is_nan() {
                out.extend_from_slice(br#""NaN""#);
            } else if value.is_sign_negative() {
                out.extend_from_slice(br#""-Infinity""#);
            } else {
                out.extend_from_slice(br#""Infinity""#);
            }
        }
    }
    struct Float32<'a>(&'a arrow_array::Float32Array);
    impl Encoder for Float32<'_> {
        fn encode(&mut self, idx: usize, out: &mut Vec<u8>) {
            use std::io::Write;
            let value = f64::from(self.0.value(idx));
            if value.is_finite() {
                let _ = write!(out, "{value}");
            } else if value.is_nan() {
                out.extend_from_slice(br#""NaN""#);
            } else if value.is_sign_negative() {
                out.extend_from_slice(br#""-Infinity""#);
            } else {
                out.extend_from_slice(br#""Infinity""#);
            }
        }
    }
    enum Binary<'a> {
        Normal(&'a arrow_array::BinaryArray),
        Large(&'a arrow_array::LargeBinaryArray),
        View(&'a arrow_array::BinaryViewArray),
    }
    impl Encoder for Binary<'_> {
        fn encode(&mut self, idx: usize, out: &mut Vec<u8>) {
            let value = match self {
                Self::Normal(a) => a.value(idx),
                Self::Large(a) => a.value(idx),
                Self::View(a) => a.value(idx),
            };
            out.push(b'"');
            out.extend_from_slice(STANDARD.encode(value).as_bytes());
            out.push(b'"');
        }
    }
    struct Quoted<'a>(NullableEncoder<'a>);
    impl Encoder for Quoted<'_> {
        fn encode(&mut self, idx: usize, out: &mut Vec<u8>) {
            out.push(b'"');
            self.0.encode(idx, out);
            out.push(b'"');
        }
    }
    struct Child<'a>(NullableEncoder<'a>);
    impl Encoder for Child<'_> {
        fn encode(&mut self, idx: usize, out: &mut Vec<u8>) {
            if self.0.is_null(idx) {
                out.extend_from_slice(b"null");
            } else {
                self.0.encode(idx, out);
            }
        }
    }
    impl EncoderFactory for JsonEncoder {
        fn make_default_encoder<'a>(
            &self,
            field: &'a FieldRef,
            array: &'a dyn Array,
            options: &'a EncoderOptions,
        ) -> std::result::Result<Option<NullableEncoder<'a>>, ArrowError> {
            static OPTIONS: std::sync::LazyLock<EncoderOptions> =
                std::sync::LazyLock::new(EncoderOptions::default);
            let export = matches!(self, JsonEncoder::Export);
            let encoder: Box<dyn Encoder + 'a> = match array.data_type() {
                DataType::Binary if !matches!(self, JsonEncoder::Rows) => {
                    Box::new(Binary::Normal(array.as_any().downcast_ref().unwrap()))
                }
                DataType::LargeBinary if !matches!(self, JsonEncoder::Rows) => {
                    Box::new(Binary::Large(array.as_any().downcast_ref().unwrap()))
                }
                DataType::BinaryView if !matches!(self, JsonEncoder::Rows) => {
                    Box::new(Binary::View(array.as_any().downcast_ref().unwrap()))
                }
                DataType::Decimal128(..) | DataType::Decimal256(..) => {
                    Box::new(Quoted(make_encoder(field, array, &OPTIONS)?))
                }
                DataType::Int64 | DataType::UInt64 if export => {
                    Box::new(Quoted(make_encoder(field, array, &OPTIONS)?))
                }
                DataType::Struct(fields) if export && is_bignumeric_type(fields) => {
                    let child = array
                        .as_any()
                        .downcast_ref::<arrow_array::StructArray>()
                        .unwrap()
                        .column(0);
                    Box::new(Child(make_encoder(&fields[0], child.as_ref(), options)?))
                }
                DataType::Float32 => Box::new(Float32(array.as_any().downcast_ref().unwrap())),
                DataType::Float64 => Box::new(Float(
                    array.as_any().downcast_ref().unwrap(),
                    make_encoder(field, array, &OPTIONS)?,
                )),
                _ => return Ok(None),
            };
            Ok(Some(NullableEncoder::new(encoder, array.nulls().cloned())))
        }
    }
    pub(super) fn json_writer_builder(encoder: JsonEncoder) -> arrow_json::WriterBuilder {
        arrow_json::WriterBuilder::new()
            .with_encoder_factory(Arc::new(encoder))
            .with_explicit_nulls(true)
    }
}

pub fn encode_json_rows(batch: &arrow_array::RecordBatch) -> Result<Vec<u8>> {
    let mut writer = json_load_writer();
    let batch = external_arrow::anonymous_names_batch(batch)?;
    let batch = json_batch(&batch)?;
    writer
        .write_batches(&[&batch])
        .map_err(|e| Error::Internal(e.to_string()))?;
    writer
        .finish()
        .map_err(|e| Error::Internal(e.to_string()))?;
    Ok(writer.into_inner())
}

pub fn json_batch(batch: &arrow_array::RecordBatch) -> Result<arrow_array::RecordBatch> {
    use arrow_array::{
        TimestampMicrosecondArray, TimestampMillisecondArray, TimestampNanosecondArray,
        TimestampSecondArray,
    };
    use arrow_schema::{DataType, IntervalUnit, TimeUnit};
    fn seconds(value: i64, divisor: i64) -> String {
        let value = i128::from(value);
        let divisor = i128::from(divisor);
        let sign = if value < 0 { "-" } else { "" };
        format!(
            "{sign}{}.{:09}",
            value.abs() / divisor,
            (value.abs() % divisor) * 1_000_000_000 / divisor
        )
    }
    let mut columns: Vec<(String, ArrayRef)> = Vec::new();
    for (field, array) in batch.schema().fields().iter().zip(batch.columns()) {
        let values: Option<Vec<Option<String>>> = match field.data_type() {
            DataType::Interval(IntervalUnit::MonthDayNano) => {
                let a = array.as_primitive::<arrow_array::types::IntervalMonthDayNanoType>();
                Some(
                    (0..a.len())
                        .map(|i| {
                            (!a.is_null(i)).then(|| {
                                let v = a.value(i);
                                interval_text(v.months, v.days, i128::from(v.nanoseconds))
                            })
                        })
                        .collect(),
                )
            }
            DataType::Binary => {
                let a = array.as_binary::<i32>();
                Some(
                    (0..a.len())
                        .map(|i| (!a.is_null(i)).then(|| STANDARD.encode(a.value(i))))
                        .collect(),
                )
            }
            DataType::LargeBinary => {
                let a = array.as_binary::<i64>();
                Some(
                    (0..a.len())
                        .map(|i| (!a.is_null(i)).then(|| STANDARD.encode(a.value(i))))
                        .collect(),
                )
            }
            DataType::Timestamp(unit, Some(_)) => {
                macro_rules! convert {
                    ($ty:ty, $divisor:expr) => {{
                        let a = array.as_any().downcast_ref::<$ty>().unwrap();
                        (0..a.len())
                            .map(|i| (!a.is_null(i)).then(|| seconds(a.value(i), $divisor)))
                            .collect()
                    }};
                }
                Some(match unit {
                    TimeUnit::Second => convert!(TimestampSecondArray, 1),
                    TimeUnit::Millisecond => convert!(TimestampMillisecondArray, 1_000),
                    TimeUnit::Microsecond => convert!(TimestampMicrosecondArray, 1_000_000),
                    TimeUnit::Nanosecond => convert!(TimestampNanosecondArray, 1_000_000_000),
                })
            }
            _ => None,
        };
        columns.push((
            field.name().clone(),
            match values {
                Some(v) => std::sync::Arc::new(StringArray::from(v)) as ArrayRef,
                None => json_interval::convert(array).unwrap_or_else(|| array.clone()),
            },
        ));
    }
    arrow_array::RecordBatch::try_from_iter(columns).map_err(|e| Error::Internal(e.to_string()))
}

fn interval_text(months: i32, days: i32, nanos: i128) -> String {
    let sign = if months < 0 { "-" } else { "" };
    let months = i64::from(months).abs();
    let time_sign = if nanos < 0 { "-" } else { "" };
    let nanos = nanos.abs();
    let hours = nanos / 3_600_000_000_000;
    let minutes = nanos / 60_000_000_000 % 60;
    let seconds = nanos / 1_000_000_000 % 60;
    let fraction = nanos % 1_000_000_000;
    let seconds = if fraction == 0 {
        seconds.to_string()
    } else {
        format!("{seconds}.{:09}", fraction)
            .trim_end_matches('0')
            .to_owned()
    };
    format!(
        "{sign}{}-{} {days} {time_sign}{hours}:{minutes}:{seconds}",
        months / 12,
        months % 12
    )
}

#[cfg(test)]
mod cancellation_registration_tests {
    use super::*;
    #[test]
    fn independent_registrations_are_removed_individually() {
        let control = QueryCancellation::default();
        let first = Connection::open_in_memory().unwrap();
        let second = Connection::open_in_memory().unwrap();
        let one = control.register(&first).unwrap();
        let two = control.register(&second).unwrap();
        assert_eq!(control.interrupts.lock().unwrap().len(), 2);
        drop(two);
        assert_eq!(control.interrupts.lock().unwrap().len(), 1);
        control.cancel();
        assert!(control.register(&second).is_err());
        drop(one);
        assert!(control.interrupts.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
mod insert_values_tests {
    use super::*;

    #[test]
    fn positional_array_projection_preserves_null_elements() {
        let db = Connection::open_in_memory().unwrap();
        let sql = "VALUES ([struct_pack(b := 7, a := 8), NULL])";
        let fields = vec![
            json!({"name":"items","type":"RECORD","mode":"REPEATED","fields":[{"name":"a","type":"INTEGER"},{"name":"b","type":"INTEGER"}]}),
        ];
        let projected = prepare_record_values(sql, &lex::tokens(sql, true), 0, &fields).unwrap();
        let row: (i64, i64, bool) = db.query_row(&format!("SELECT items[1].a, items[1].b, items[2] IS NULL FROM (VALUES {projected}) t(items)"), [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(row, (7, 8, true));
    }
}
