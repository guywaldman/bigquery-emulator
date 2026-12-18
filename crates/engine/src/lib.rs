mod bignumeric;
mod external_arrow;
pub use external_arrow::{external_arrow_batch, external_arrow_batch_with_precision};
pub use temporal::{format_pico_timestamp, parse_pico_timestamp};
mod catalog;
pub use catalog::validate_external_config;
mod collation;
mod ddl;
mod diagnostics;
mod distance;
#[cfg(feature = "geo")]
mod geo;
#[cfg(feature = "geo")]
mod geo_info;
mod hashes;
mod history;
mod jobs;
mod json_mutation;
mod lex;
mod numeric_functions;
mod partition;
mod regex_extract;
mod result_names;
mod rows;
mod script;
mod string_functions;
mod struct_eq;
mod temporal;
mod type_names;
pub use jobs::schema_from_arrow;
mod types;
mod wildcard;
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

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Initialization(&'static str),
    Invalid(String),
    InvalidQuery(String),
    NotFound(String),
    Conflict(String),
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

/// Shared DuckDB-backed catalog and query engine.
#[derive(Clone)]
pub struct Engine {
    db: Arc<Mutex<Connection>>,
    anonymous_results: Arc<Mutex<AnonymousResults>>,
    history: Arc<Mutex<history::History>>,
    table_creations: Arc<[Mutex<()>; 64]>,
    sessions: Arc<Mutex<std::collections::HashMap<(String, String), Session>>>,
    partitions_present: Arc<std::sync::atomic::AtomicBool>,
    cancellation: Option<Arc<QueryCancellation>>,
}

#[derive(Default)]
pub struct QueryCancellation {
    cancelled: std::sync::atomic::AtomicBool,
    interrupt: Mutex<Option<Arc<duckdb::InterruptHandle>>>,
}

impl QueryCancellation {
    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(handle) = self.interrupt.lock()
            && let Some(handle) = handle.as_ref()
        {
            handle.interrupt();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Invalid("Job execution was cancelled".into()))
        } else {
            Ok(())
        }
    }

    fn register(&self, db: &Connection) -> Result<InterruptRegistration<'_>> {
        let mut slot = self
            .interrupt
            .lock()
            .map_err(|_| Error::Internal("cancellation unavailable".into()))?;
        self.check()?;
        *slot = Some(db.interrupt_handle());
        Ok(InterruptRegistration(self))
    }
}

struct InterruptRegistration<'a>(&'a QueryCancellation);
impl Drop for InterruptRegistration<'_> {
    fn drop(&mut self) {
        if let Ok(mut handle) = self.0.interrupt.lock() {
            *handle = None;
        }
    }
}
struct Session {
    connection: Arc<Mutex<Connection>>,
    last_used: std::time::Instant,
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
        let db = match path {
            Some(p) => Connection::open(p),
            None => Connection::open_in_memory(),
        }
        .map_err(|_| Error::Initialization("unable to open database"))?;
        // Builds with ICU inherit the host time zone. Minimal builds already use UTC.
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM duckdb_settings() WHERE name = 'TimeZone')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            db.execute_batch("SET GLOBAL TimeZone='UTC'")?;
        }
        db.execute_batch("SET enable_external_access=false; SET GLOBAL default_null_order='NULLS_FIRST_ON_ASC_LAST_ON_DESC'; SET lock_configuration=true; CREATE TABLE IF NOT EXISTS bq_datasets (project VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,name)); CREATE TABLE IF NOT EXISTS bq_routines (project VARCHAR, dataset VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,dataset,name)); CREATE TABLE IF NOT EXISTS bq_empty_tables (project VARCHAR, dataset VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,dataset,name))")?;
        let partitions_present = partition::initialize(&db)?;
        bignumeric::install(&db)?;
        numeric_functions::install(&db)?;
        distance::install(&db)?;
        regex_extract::install(&db)?;
        hashes::install(&db)?;
        temporal::install(&db)?;
        string_functions::install(&db)?;
        json_mutation::install(&db)?;
        type_names::install(&db)?;
        struct_eq::install(&db)?;
        db.execute_batch(include_str!("bignumeric.sql"))?;
        db.execute_batch(include_str!("operators.sql"))?;
        db.execute_batch(include_str!("numeric_functions.sql"))?;
        db.execute_batch(include_str!("distance.sql"))?;
        db.execute_batch(include_str!("math.sql"))?;
        db.execute_batch(include_str!("json.sql"))?;
        db.execute_batch(include_str!("ranges.sql"))
            .map_err(|_| Error::Initialization("unable to initialize range functions"))?;
        #[cfg(feature = "geo")]
        geo::install(&db)?;
        #[cfg(not(feature = "geo"))]
        db.execute_batch("SET search_path='bq_internal,main'")?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
            anonymous_results: Arc::default(),
            history: Arc::default(),
            partitions_present: Arc::new(std::sync::atomic::AtomicBool::new(partitions_present)),
            cancellation: None,
            table_creations: Arc::new(std::array::from_fn(|_| Mutex::new(()))),
            sessions: Arc::new(Mutex::new(std::collections::HashMap::new())),
        })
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
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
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
        let meta = self.get_table(p, d, t)?;
        let fields = meta["schema"]["fields"].as_array().unwrap();
        let _history_mutation = self.history_table_mutation(p, d, t)?;
        let db = self.lock()?;
        transaction(&db, || Self::append_rows(&db, &ns(p, d), t, fields, rows))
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
        let repeated = fields.iter().any(rows::has_repeated);
        let nested_bytes = fields.iter().any(rows::has_nested_bytes);
        let pico_timestamps = fields.iter().any(rows::has_pico_timestamp);
        let bignumeric_fields: Vec<bool> = fields.iter().map(rows::has_bignumeric).collect();
        #[cfg(feature = "geo")]
        let geography = fields.iter().any(geo::contains_geography);
        #[cfg(not(feature = "geo"))]
        let geography = false;
        let mut appender = db.appender_to_db(t, schema)?;
        let mut rows = rows.into_iter();
        loop {
            let batch: Vec<&Value> = rows.by_ref().take(256).collect();
            if batch.is_empty() {
                break;
            }
            let normalized = if repeated || geography || nested_bytes || pico_timestamps {
                let mut normalized: Vec<Value> = batch.iter().map(|row| (*row).clone()).collect();
                if repeated {
                    rows::normalize_repeated(&mut normalized, fields)?;
                }
                if nested_bytes {
                    for row in &mut normalized {
                        for field in fields.iter().filter(|field| rows::has_nested_bytes(field)) {
                            if let Some(value) =
                                field["name"].as_str().and_then(|name| row.get_mut(name))
                            {
                                rows::normalize_nested_bytes(
                                    value,
                                    field,
                                    field["mode"] == "REPEATED",
                                )?;
                            }
                        }
                    }
                }
                if pico_timestamps {
                    for row in &mut normalized {
                        for field in fields
                            .iter()
                            .filter(|field| rows::has_pico_timestamp(field))
                        {
                            if let Some(value) =
                                field["name"].as_str().and_then(|name| row.get_mut(name))
                            {
                                rows::normalize_pico_timestamp(
                                    value,
                                    field,
                                    field["mode"] == "REPEATED",
                                )?;
                            }
                        }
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
                                Value::Number(x) if field["type"] == "TIMESTAMP" => {
                                    let micros = x.as_f64().unwrap() * 1_000_000.0;
                                    if !micros.is_finite()
                                        || micros < i64::MIN as f64
                                        || micros >= i64::MAX as f64
                                    {
                                        return Err(Error::Invalid(
                                            "Invalid timestamp value".into(),
                                        ));
                                    }
                                    duckdb::types::Value::Timestamp(
                                        duckdb::types::TimeUnit::Microsecond,
                                        micros.round() as i64,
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
        self.with_translation_cancellation(|| {
            self.stream_mode(p, sql, config, QueryMode::GoogleSql, consume)
        })
    }
    pub fn stream_native(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
    ) -> Result<()> {
        self.stream_mode(p, sql, config, QueryMode::Native, consume)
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
        self.stream_mode(p, sql, config, QueryMode::DryRun, |_| Ok(()))
    }
    pub fn describe_query(&self, p: &str, sql: &str, config: &Value) -> Result<(Value, u64)> {
        let default = config["defaultDataset"]["datasetId"].as_str();
        let project = config["defaultDataset"]["projectId"].as_str().unwrap_or(p);
        let (sql, values) = bind_sql(project, default, sql, config)?;
        let db = self.lock()?.try_clone()?;
        #[cfg(feature = "geo")]
        geo::configure(&db)?;
        #[cfg(not(feature = "geo"))]
        db.execute_batch("SET search_path='bq_internal,main'")?;
        let sql = wildcard::expand(&db, sql)?;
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
        fn scan_rows(node: &Value) -> u64 {
            let own = if node["name"]
                .as_str()
                .is_some_and(|name| matches!(name.trim(), "SEQ_SCAN" | "TABLE_SCAN"))
            {
                node["extra_info"]["Estimated Cardinality"]
                    .as_str()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0)
            } else {
                0
            };
            node["children"]
                .as_array()
                .into_iter()
                .flatten()
                .fold(own, |sum, child| sum.saturating_add(scan_rows(child)))
        }
        let plan: Value =
            serde_json::from_str(&plan).map_err(|e| Error::Internal(e.to_string()))?;
        let rows = plan
            .as_array()
            .into_iter()
            .flatten()
            .fold(0u64, |sum, node| sum.saturating_add(scan_rows(node)));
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
        Ok((json!({"fields":fields}), rows.saturating_mul(width)))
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
        self.history
            .lock()
            .map_err(|_| Error::Internal("history unavailable".into()))?
            .begin(&scope);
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

    fn session(&self, project: &str, id: &str) -> Result<Arc<Mutex<Connection>>> {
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

    fn stream_mode(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        mode: QueryMode,
        mut consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
    ) -> Result<()> {
        if let Some(control) = &self.cancellation {
            control.check()?;
        }
        let default = config
            .pointer("/defaultDataset/datasetId")
            .and_then(Value::as_str);
        let default_project = config
            .pointer("/defaultDataset/projectId")
            .and_then(Value::as_str)
            .unwrap_or(p);
        let keyword = googlesql::first_keyword(sql).to_ascii_uppercase();
        let ddl_tokens =
            if mode == QueryMode::GoogleSql && matches!(keyword.as_str(), "CREATE" | "DROP") {
                lex::tokens(sql, true)
            } else {
                Vec::new()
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
        let _history_mutation = if mode == QueryMode::GoogleSql
            && (googlesql::is_dml(sql)
                || matches!(
                    keyword.as_str(),
                    "CREATE" | "DROP" | "ALTER" | "TRUNCATE" | "CHECKPOINT" | "VACUUM"
                )) {
            let tokens = lex::tokens(sql, true);
            let is = |index: usize, word: &str| {
                tokens
                    .get(index)
                    .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
            };
            let mut index = match keyword.as_str() {
                "UPDATE" => Some(1),
                "INSERT" | "MERGE" if is(1, "INTO") => Some(2),
                "DELETE" if is(1, "FROM") => Some(2),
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
            Some(self.history_scope(scope)?)
        } else {
            None
        };
        let internal = mode == QueryMode::Native;
        if mode == QueryMode::GoogleSql
            && !ddl_tokens.is_empty()
            && ddl::execute(self, default_project, default, sql, config, &ddl_tokens)?
        {
            return Ok(());
        }
        let location = config["location"].as_str().unwrap_or("US").to_owned();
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
            let is = |i: usize, word: &str| {
                tokens
                    .get(i)
                    .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(word))
            };
            if is(0, "CREATE")
                && (is(1, "TEMP") || is(1, "TEMPORARY"))
                && is(2, "TABLE")
                && tokens.get(4).is_some_and(|t| t.text == "(")
            {
                let mut depth = 0usize;
                let mut close = None;
                for (i, token) in tokens.iter().enumerate().skip(4) {
                    if !token.quoted && token.text == "(" {
                        depth += 1;
                    }
                    if !token.quoted && token.text == ")" {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            close = Some(i);
                            break;
                        }
                    }
                }
                if let Some(close) = close.filter(|i| is(i + 1, "AS")) {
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
                    let (query, query_values) = bind_sql(
                        default_project,
                        default,
                        &sql[tokens[close + 1].end..],
                        config,
                    )?;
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
        let (sql, values) = if internal {
            (sql.to_owned(), Vec::new())
        } else {
            bind_sql(default_project, default, sql, config)?
        };
        if let Some(control) = &self.cancellation {
            control.check()?;
        }
        let session = config["__sessionId"]
            .as_str()
            .map(|id| self.session(p, id))
            .transpose()?;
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
            let mut prepared_sql = wildcard::expand(db, sql)?;
            let candidate_stmt = if !internal
                && prepared_sql.contains("STRUCT(")
                && let Some(candidate) = lex::retry_unnest_struct_fields(&prepared_sql)
            {
                match db.prepare(&candidate) {
                    Ok(stmt) => {
                        prepared_sql = candidate;
                        Some(stmt)
                    }
                    Err(error)
                        if error.to_string().contains(
                            "UNNEST() can only be applied to lists, structs and NULL",
                        ) =>
                    {
                        None
                    }
                    Err(error) => {
                        return Err(diagnostics::query(
                            error,
                            Some(&original_sql),
                            default_project,
                            default,
                            &location,
                        ));
                    }
                }
            } else {
                None
            };
            let mut stmt = if let Some(stmt) = candidate_stmt {
                stmt
            } else {
                match db.prepare(&prepared_sql) {
                    Err(error)
                        if !internal
                            && error
                                .to_string()
                                .starts_with("Binder Error: Referenced column ") =>
                    {
                        if let Some(rewritten) = lex::retry_unnest_struct_fields(&prepared_sql) {
                            prepared_sql = rewritten;
                            db.prepare(&prepared_sql).map_err(|e| {
                                diagnostics::query(
                                    e,
                                    Some(&original_sql),
                                    default_project,
                                    default,
                                    &location,
                                )
                            })?
                        } else {
                            return Err(diagnostics::query(
                                error,
                                Some(&original_sql),
                                default_project,
                                default,
                                &location,
                            ));
                        }
                    }
                    Err(error)
                        if !internal
                            && error
                                .to_string()
                                .contains("unordered_map::at: key not found") =>
                    {
                        prepared_sql =
                            lex::retry_correlated_equality(&prepared_sql).ok_or(error)?;
                        db.prepare(&prepared_sql).map_err(|e| {
                            diagnostics::query(
                                e,
                                Some(&original_sql),
                                default_project,
                                default,
                                &location,
                            )
                        })?
                    }
                    Err(error) if !internal && error.to_string().contains("(STRUCT(") => {
                        prepared_sql = lex::struct_subscripts(db, &prepared_sql).ok_or(error)?;
                        db.prepare(&prepared_sql).map_err(|e| {
                            diagnostics::query(
                                e,
                                Some(&original_sql),
                                default_project,
                                default,
                                &location,
                            )
                        })?
                    }
                    result => result.map_err(|e| {
                        diagnostics::query(
                            e,
                            Some(&original_sql),
                            default_project,
                            default,
                            &location,
                        )
                    })?,
                }
            };
            if !internal && let Some(ordered) = lex::bignumeric_order(&prepared_sql, &stmt) {
                drop(stmt);
                stmt = db.prepare(&ordered).map_err(|e| {
                    diagnostics::query(e, Some(&original_sql), default_project, default, &location)
                })?;
            }
            if mode == QueryMode::DryRun {
                return Ok(());
            }
            let json_columns: Vec<bool> = (0..stmt.column_count())
                .map(|index| {
                    stmt.column_logical_type(index)
                        .get_alias()
                        .is_some_and(|alias| alias.eq_ignore_ascii_case("JSON"))
                })
                .collect();
            let batches = stmt
                .stream_arrow(duckdb::params_from_iter(values.iter()))
                .map_err(|e| {
                    diagnostics::query(e, Some(&original_sql), default_project, default, &location)
                })?;
            let original_schema = batches.get_schema();
            let schema = if (!internal || json_columns.iter().any(|json| *json))
                && json_columns.len() == original_schema.fields().len()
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
                    .zip(&json_columns)
                    .zip(names)
                    .map(|((field, json), name)| {
                        let mut field = field.as_ref().clone().with_name(name);
                        if *json
                            || direct_geography
                                .iter()
                                .any(|name| name.eq_ignore_ascii_case(field.name()))
                        {
                            let mut metadata = field.metadata().clone();
                            metadata.insert(
                                "bq.logical_type",
                                if *json { "JSON" } else { "GEOGRAPHY" },
                            );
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

            let mut any = false;
            for batch in batches {
                any = true;
                let batch = batch.map_err(|e| {
                    diagnostics::query(e, Some(&original_sql), default_project, default, &location)
                })?;
                let batch = if batch.schema() != schema {
                    arrow_array::RecordBatch::try_new(schema.clone(), batch.columns().to_vec())
                        .map_err(|e| Error::Internal(e.to_string()))?
                } else {
                    batch
                };
                consume(batch)?;
            }
            if !any {
                consume(arrow_array::RecordBatch::new_empty(schema))?;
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
                script::execute(self, p, sql, config)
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
        self.stream_mode(p, sql, config, mode, |batch| {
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
        let dml_affected_rows = if googlesql::is_dml(sql) {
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
    let (sql, params) = googlesql::translate_typed(project, default, sql, &|parameter| {
        lookup(parameter)
            .map(|entry| types::parameter_sql_type(&entry["parameterType"], 0))
            .transpose()
    })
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
    json_rows_writer_impl(false)
}
pub fn json_load_writer() -> arrow_json::ArrayWriter<Vec<u8>> {
    json_rows_writer_impl(true)
}

fn json_rows_writer_impl(base64_binary: bool) -> arrow_json::ArrayWriter<Vec<u8>> {
    use arrow_json::writer::{
        Encoder, EncoderFactory, EncoderOptions, NullableEncoder, make_encoder,
    };
    use arrow_schema::{ArrowError, DataType, FieldRef};

    #[derive(Debug)]
    struct Numbers(bool);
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
    impl EncoderFactory for Numbers {
        fn make_default_encoder<'a>(
            &self,
            field: &'a FieldRef,
            array: &'a dyn Array,
            _: &'a EncoderOptions,
        ) -> std::result::Result<Option<NullableEncoder<'a>>, ArrowError> {
            static OPTIONS: std::sync::LazyLock<EncoderOptions> =
                std::sync::LazyLock::new(EncoderOptions::default);
            let encoder: Box<dyn Encoder + 'a> = match array.data_type() {
                DataType::Binary if self.0 => {
                    Box::new(Binary::Normal(array.as_any().downcast_ref().unwrap()))
                }
                DataType::LargeBinary if self.0 => {
                    Box::new(Binary::Large(array.as_any().downcast_ref().unwrap()))
                }
                DataType::BinaryView if self.0 => {
                    Box::new(Binary::View(array.as_any().downcast_ref().unwrap()))
                }
                DataType::Decimal128(..) | DataType::Decimal256(..) => {
                    Box::new(Quoted(make_encoder(field, array, &OPTIONS)?))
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
    arrow_json::WriterBuilder::new()
        .with_encoder_factory(Arc::new(Numbers(base64_binary)))
        .with_explicit_nulls(true)
        .build(Vec::new())
}

pub fn encode_json_rows(batch: &arrow_array::RecordBatch) -> Result<Vec<u8>> {
    let mut writer = json_rows_writer_impl(true);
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
        BinaryArray, IntervalMonthDayNanoArray, LargeBinaryArray, TimestampMicrosecondArray,
        TimestampMillisecondArray, TimestampNanosecondArray, TimestampSecondArray,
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
                let a = array
                    .as_any()
                    .downcast_ref::<IntervalMonthDayNanoArray>()
                    .unwrap();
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
                let a = array.as_any().downcast_ref::<BinaryArray>().unwrap();
                Some(
                    (0..a.len())
                        .map(|i| (!a.is_null(i)).then(|| STANDARD.encode(a.value(i))))
                        .collect(),
                )
            }
            DataType::LargeBinary => {
                let a = array.as_any().downcast_ref::<LargeBinaryArray>().unwrap();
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
                None => array.clone(),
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
