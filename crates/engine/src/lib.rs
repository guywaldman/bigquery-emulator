mod bignumeric;
mod external_arrow;
pub use external_arrow::external_arrow_batch;
mod catalog;
mod ddl;
mod diagnostics;
#[cfg(feature = "geo")]
mod geo;
mod hashes;
mod jobs;
mod json_mutation;
mod lex;
mod numeric_functions;
mod regex_extract;
mod result_names;
mod rows;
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

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Invalid(String),
    InvalidQuery(String),
    NotFound(String),
    Conflict(String),
    Internal(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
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
use bq_sql::{ns, tbl};
pub fn table_sql(p: &str, d: &str, t: &str) -> Result<String> {
    Ok(format!("SELECT * FROM {}", tbl(p, d, t)))
}
impl Engine {
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let db = match path {
            Some(p) => Connection::open(p)?,
            None => Connection::open_in_memory()?,
        };
        // Builds with ICU inherit the host time zone. Minimal builds already use UTC.
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM duckdb_settings() WHERE name = 'TimeZone')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            db.execute_batch("SET GLOBAL TimeZone='UTC'")?;
        }
        db.execute_batch("SET enable_external_access=false; SET GLOBAL default_null_order='NULLS_FIRST_ON_ASC_LAST_ON_DESC'; SET lock_configuration=true; CREATE TABLE IF NOT EXISTS bq_datasets (project VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,name)); CREATE TABLE IF NOT EXISTS bq_routines (project VARCHAR, dataset VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,dataset,name))")?;
        bignumeric::install(&db)?;
        numeric_functions::install(&db)?;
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
        db.execute_batch(include_str!("math.sql"))?;
        db.execute_batch(include_str!("json.sql"))?;
        db.execute_batch(include_str!("ranges.sql"))?;
        #[cfg(feature = "geo")]
        geo::install(&db)?;
        #[cfg(not(feature = "geo"))]
        db.execute_batch("SET search_path='bq_internal,main'")?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
            anonymous_results: Arc::default(),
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
            let normalized = if repeated || geography {
                let mut normalized: Vec<Value> = batch.iter().map(|row| (*row).clone()).collect();
                if repeated {
                    rows::normalize_repeated(&mut normalized, fields)?;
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
                                Value::Number(x) => {
                                    if let Some(i) = x.as_i64() {
                                        i.into()
                                    } else {
                                        x.as_f64().unwrap().into()
                                    }
                                }
                                Value::String(x) if field["type"] == "BYTES" => {
                                    duckdb::types::Value::Blob(STANDARD.decode(x).map_err(
                                        |_| {
                                            Error::Invalid(format!(
                                                "Invalid base64 value for field {n}"
                                            ))
                                        },
                                    )?)
                                }
                                Value::String(x) => x.clone().into(),
                                x => x.to_string().into(),
                            })
                        },
                    )
                    .collect::<Result<_>>()?;
                appender
                    .append_row(duckdb::appender_params_from_iter(vals.iter()))
                    .map_err(|_| Error::Invalid("Invalid row value".into()))?;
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
        self.stream_mode(p, sql, config, QueryMode::GoogleSql, consume)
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
        let keyword = bq_sql::first_keyword(sql);
        if !keyword.eq_ignore_ascii_case("SELECT")
            && !keyword.eq_ignore_ascii_case("WITH")
            && !bq_sql::is_dml(sql)
        {
            return Err(Error::InvalidQuery(
                "Expected a query or DML statement".into(),
            ));
        }
        self.stream_mode(p, sql, config, QueryMode::DryRun, |_| Ok(()))
    }
    fn stream_mode(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        mode: QueryMode,
        mut consume: impl FnMut(arrow_array::RecordBatch) -> Result<()> + Send,
    ) -> Result<()> {
        let default = config
            .pointer("/defaultDataset/datasetId")
            .and_then(Value::as_str);
        let default_project = config
            .pointer("/defaultDataset/projectId")
            .and_then(Value::as_str)
            .unwrap_or(p);
        let internal = mode == QueryMode::Native;
        if mode == QueryMode::GoogleSql
            && ddl::execute(self, default_project, default, sql, config)?
        {
            return Ok(());
        }
        let location = config["location"].as_str().unwrap_or("US").to_owned();
        let original_sql = sql.to_owned();
        tracing::trace!(stage = "translation", "query stage");
        let (sql, values) = if internal {
            (sql.to_owned(), Vec::new())
        } else {
            bind_sql(default_project, default, sql, config)?
        };
        let db = self.lock()?.try_clone()?;
        #[cfg(feature = "geo")]
        geo::configure(&db)?;
        #[cfg(not(feature = "geo"))]
        db.execute_batch("SET search_path='bq_internal,main'")?;
        let sql = wildcard::expand(&db, sql)?;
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
            let mut prepared_sql = sql;
            let mut stmt = match db.prepare(&prepared_sql) {
                Err(error) if !internal && error.to_string().contains("(STRUCT(") => {
                    prepared_sql = lex::struct_subscripts(&db, &prepared_sql).ok_or(error)?;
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
                    diagnostics::query(e, Some(&original_sql), default_project, default, &location)
                })?,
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
                        if *json {
                            let mut metadata = field.metadata().clone();
                            metadata.insert("bq.logical_type", "JSON");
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
        if large_with || deep {
            let span = tracing::Span::current();
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let _guard = span.enter();
                        execute()
                    })
                    .map_err(|e| Error::Internal(e.to_string()))?
                    .join()
                    .map_err(|_| Error::Internal("query worker panicked".into()))?
            })
        } else {
            execute()
        }
    }
    pub fn query(&self, p: &str, sql: &str, config: &Value) -> Result<QueryResult> {
        self.query_mode(p, sql, config, QueryMode::GoogleSql)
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
        let dml_affected_rows = if bq_sql::is_dml(sql) {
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
        let count = self.query_mode(
            p,
            &format!("SELECT count(*) AS n FROM {}", tbl(p, d, t)),
            &json!({}),
            QueryMode::Native,
        )?;
        let total = count.rows[0]["n"]
            .as_u64()
            .ok_or_else(|| Error::Internal("invalid row count".into()))?;
        let mut result = self.query_mode(
            p,
            &format!("{} LIMIT {} OFFSET {}", table_sql(p, d, t)?, limit, offset),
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
    let lookup = |parameter: &bq_sql::Parameter| match parameter {
        bq_sql::Parameter::Named(name) => named.get(name.as_str()).copied(),
        bq_sql::Parameter::Positional(index) => configured.get(*index),
    };
    let (sql, params) = bq_sql::translate_typed(project, default, sql, &|parameter| {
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
                    bq_sql::Parameter::Named(name) => format!("missing parameter {name}"),
                    bq_sql::Parameter::Positional(_) => "missing positional parameter".into(),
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
    use arrow_json::writer::{
        Encoder, EncoderFactory, EncoderOptions, NullableEncoder, make_encoder,
    };
    use arrow_schema::{ArrowError, DataType, FieldRef};

    #[derive(Debug)]
    struct Numbers;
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
                DataType::Decimal128(..) | DataType::Decimal256(..) => {
                    Box::new(Quoted(make_encoder(field, array, &OPTIONS)?))
                }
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
        .with_encoder_factory(Arc::new(Numbers))
        .with_explicit_nulls(true)
        .build(Vec::new())
}

pub fn encode_json_rows(batch: &arrow_array::RecordBatch) -> Result<Vec<u8>> {
    let mut writer = json_rows_writer();
    let batch = json_batch(batch)?;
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
