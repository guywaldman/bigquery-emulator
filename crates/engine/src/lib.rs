use arrow_array::{Array, ArrayRef, StringArray};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use duckdb::{Connection, params};
use serde_json::{Value, json};
use std::{
    fmt,
    path::Path,
    sync::{Arc, Mutex},
};

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Invalid(String),
    NotFound(String),
    Conflict(String),
    Internal(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(s) | Self::NotFound(s) | Self::Conflict(s) | Self::Internal(s) => {
                f.write_str(s)
            }
        }
    }
}
impl std::error::Error for Error {}
impl From<duckdb::Error> for Error {
    fn from(e: duckdb::Error) -> Self {
        Self::Invalid(e.to_string())
    }
}
#[derive(Clone)]
pub struct Engine {
    db: Arc<Mutex<Connection>>,
}
pub struct QueryResult {
    pub schema: Value,
    pub rows: Vec<Value>,
    pub total_rows: u64,
}
use bq_sql::{ident, ns, tbl};
pub fn table_sql(p: &str, d: &str, t: &str) -> Result<String> {
    Ok(format!("SELECT * FROM {}", tbl(p, d, t)))
}
impl Engine {
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let db = match path {
            Some(p) => Connection::open(p)?,
            None => Connection::open_in_memory()?,
        };
        db.execute_batch("SET enable_external_access=false; SET lock_configuration=true; CREATE TABLE IF NOT EXISTS bq_datasets (project VARCHAR, name VARCHAR, resource VARCHAR, PRIMARY KEY(project,name))")?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
        })
    }
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.db.lock().map_err(|e| Error::Internal(e.to_string()))
    }
    pub fn create_dataset(&self, p: &str, mut v: Value) -> Result<Value> {
        let d = v
            .pointer("/datasetReference/datasetId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Invalid("missing datasetId".into()))?
            .to_owned();
        v["datasetReference"] = json!({"projectId":p,"datasetId":d});
        v["id"] = json!(format!("{p}:{d}"));
        v["kind"] = json!("bigquery#dataset");
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            let exists: i64 = db.query_row(
                "SELECT count(*) FROM bq_datasets WHERE project=? AND name=?",
                params![p, d],
                |r| r.get(0),
            )?;
            if exists != 0 {
                return Err(Error::Conflict("dataset already exists".into()));
            }
            db.execute(
                "INSERT INTO bq_datasets VALUES (?, ?, ?)",
                params![p, d, v.to_string()],
            )?;
            db.execute_batch(&format!("CREATE SCHEMA {}", ident(&ns(p, &d))))?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result?;
        Ok(v)
    }
    pub fn get_dataset(&self, p: &str, d: &str) -> Result<Value> {
        let db = self.lock()?;
        let mut stmt = db.prepare("SELECT resource FROM bq_datasets WHERE project=? AND name=?")?;
        let mut rows = stmt.query(params![p, d])?;
        let row = rows
            .next()?
            .ok_or_else(|| Error::NotFound("dataset not found".into()))?;
        let resource: String = row.get(0)?;
        serde_json::from_str(&resource).map_err(|e| Error::Internal(e.to_string()))
    }
    pub fn list_datasets(&self, p: &str) -> Result<Vec<Value>> {
        let db = self.lock()?;
        let mut stmt =
            db.prepare("SELECT resource FROM bq_datasets WHERE project=? ORDER BY name")?;
        let rows = stmt.query_map(params![p], |r| r.get::<_, String>(0))?;
        rows.map(|r| serde_json::from_str(&r?).map_err(|e| Error::Internal(e.to_string())))
            .collect()
    }
    pub fn delete_dataset(&self, p: &str, d: &str, cascade: bool) -> Result<()> {
        self.get_dataset(p, d)?;
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            db.execute_batch(&format!(
                "DROP SCHEMA {} {}",
                ident(&ns(p, d)),
                if cascade { "CASCADE" } else { "RESTRICT" }
            ))?;
            db.execute(
                "DELETE FROM bq_datasets WHERE project=? AND name=?",
                params![p, d],
            )?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result
    }
    pub fn create_table(&self, p: &str, d: &str, mut v: Value) -> Result<Value> {
        self.get_dataset(p, d)?;
        let t = v
            .pointer("/tableReference/tableId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Invalid("missing tableId".into()))?
            .to_owned();
        let fields = v
            .pointer("/schema/fields")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Invalid("missing schema fields".into()))?;
        let mut cols = Vec::new();
        for f in fields {
            if f["mode"]
                .as_str()
                .is_some_and(|m| m.eq_ignore_ascii_case("REPEATED"))
            {
                return Err(Error::Invalid("REPEATED fields are unsupported".into()));
            }
            let name = f["name"]
                .as_str()
                .ok_or_else(|| Error::Invalid("missing field name".into()))?;
            let typ = match f["type"]
                .as_str()
                .unwrap_or("STRING")
                .to_uppercase()
                .as_str()
            {
                "STRING" => "VARCHAR",
                "INTEGER" | "INT64" => "BIGINT",
                "FLOAT" | "FLOAT64" => "DOUBLE",
                "BOOLEAN" | "BOOL" => "BOOLEAN",
                "BYTES" => "BLOB",
                "DATE" => "DATE",
                "TIMESTAMP" => "TIMESTAMPTZ",
                "DATETIME" => "TIMESTAMP",
                "NUMERIC" => "DECIMAL(38,9)",
                _ => return Err(Error::Invalid("unsupported field type".into())),
            };
            cols.push(format!(
                "{} {}{}",
                ident(name),
                typ,
                if f["mode"] == "REQUIRED" {
                    " NOT NULL"
                } else {
                    ""
                }
            ));
        }
        v["tableReference"] = json!({"projectId":p,"datasetId":d,"tableId":t});
        v["id"] = json!(format!("{p}:{d}.{t}"));
        v["kind"] = json!("bigquery#table");
        v["type"] = json!("TABLE");
        let db = self.lock()?;
        let exists: i64 = db.query_row(
            "SELECT count(*) FROM information_schema.tables WHERE table_schema=? AND table_name=?",
            params![ns(p, d), t],
            |r| r.get(0),
        )?;
        if exists != 0 {
            return Err(Error::Conflict("table already exists".into()));
        }
        db.execute_batch(&format!(
            "CREATE TABLE {} ({})",
            tbl(p, d, &t),
            cols.join(",")
        ))?;
        Ok(v)
    }
    pub fn get_table(&self, p: &str, d: &str, t: &str) -> Result<Value> {
        let db = self.lock()?;
        let mut stmt = db.prepare("SELECT column_name, data_type, is_nullable FROM information_schema.columns WHERE table_schema=? AND table_name=? ORDER BY ordinal_position")?;
        let fields: Vec<Value> = stmt.query_map(params![ns(p,d),t], |row| {
            let name: String = row.get(0)?;
            let data_type: String = row.get(1)?;
            let nullable: String = row.get(2)?;
            let typ = match data_type.as_str() {
                "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" => "INTEGER",
                "FLOAT" | "DOUBLE" => "FLOAT", "BOOLEAN" => "BOOLEAN", "BLOB" => "BYTES",
                "DATE" => "DATE", "TIMESTAMP" => "DATETIME", "TIMESTAMP WITH TIME ZONE" => "TIMESTAMP",
                _ if data_type.starts_with("DECIMAL") => "NUMERIC", _ => "STRING",
            };
            Ok(json!({"name":name,"type":typ,"mode":if nullable == "YES" {"NULLABLE"} else {"REQUIRED"}}))
        })?.collect::<std::result::Result<_,_>>()?;
        if fields.is_empty() {
            return Err(Error::NotFound("table not found".into()));
        }
        Ok(
            json!({"kind":"bigquery#table","id":format!("{p}:{d}.{t}"),"type":"TABLE","tableReference":{"projectId":p,"datasetId":d,"tableId":t},"schema":{"fields":fields}}),
        )
    }
    pub fn list_tables(&self, p: &str, d: &str) -> Result<Vec<Value>> {
        self.get_dataset(p, d)?;
        let db = self.lock()?;
        let mut stmt = db.prepare("SELECT table_name FROM information_schema.tables WHERE table_schema=? ORDER BY table_name")?;
        let rows = stmt.query_map(params![ns(p, d)], |row| row.get::<_, String>(0))?;
        rows.map(|row| { let t = row?; Ok(json!({"kind":"bigquery#table","id":format!("{p}:{d}.{t}"),"type":"TABLE","tableReference":{"projectId":p,"datasetId":d,"tableId":t}})) }).collect()
    }
    pub fn delete_table(&self, p: &str, d: &str, t: &str) -> Result<()> {
        self.get_table(p, d, t)?;
        let db = self.lock()?;
        db.execute_batch(&format!("DROP TABLE {}", tbl(p, d, t)))?;
        Ok(())
    }
    pub fn insert(&self, p: &str, d: &str, t: &str, rows: &[Value]) -> Result<()> {
        let meta = self.get_table(p, d, t)?;
        let fields = meta["schema"]["fields"].as_array().unwrap();
        let names: Vec<&str> = fields.iter().map(|f| f["name"].as_str().unwrap()).collect();
        let db = self.lock()?;
        db.execute_batch("BEGIN")?;
        let result = (|| -> Result<()> {
            let mut appender = db.appender_to_db(t, &ns(p, d))?;
            for row in rows {
                let object = row
                    .as_object()
                    .ok_or_else(|| Error::Invalid("row must be an object".into()))?;
                if let Some(name) = object.keys().find(|name| !names.contains(&name.as_str())) {
                    return Err(Error::Invalid(format!("unknown field {name}")));
                }
                let vals: Vec<duckdb::types::Value> =
                    names
                        .iter()
                        .zip(fields)
                        .map(|(n, field)| -> Result<duckdb::types::Value> {
                            Ok(match &row[*n] {
                                Value::Null => duckdb::types::Value::Null,
                                Value::Bool(x) => (*x).into(),
                                Value::Number(x) => {
                                    if let Some(i) = x.as_i64() {
                                        i.into()
                                    } else {
                                        x.as_f64().unwrap().into()
                                    }
                                }
                                Value::String(x) if field["type"] == "BYTES" => {
                                    duckdb::types::Value::Blob(STANDARD.decode(x).map_err(|e| {
                                        Error::Invalid(format!("invalid base64: {e}"))
                                    })?)
                                }
                                Value::String(x) => x.clone().into(),
                                x => x.to_string().into(),
                            })
                        })
                        .collect::<Result<_>>()?;
                appender.append_row(duckdb::appender_params_from_iter(vals.iter()))?;
            }
            appender.flush()?;
            Ok(())
        })();
        if result.is_ok() {
            db.execute_batch("COMMIT")?
        } else {
            db.execute_batch("ROLLBACK")?
        }
        result
    }
    fn bind(params: &[bq_sql::Parameter], config: &Value) -> Result<Vec<duckdb::types::Value>> {
        let configured = config["queryParameters"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        params
            .iter()
            .map(|param| {
                let param = match param {
                    bq_sql::Parameter::Named(name) => configured
                        .iter()
                        .find(|v| v["name"] == *name)
                        .ok_or_else(|| Error::Invalid(format!("missing parameter {name}")))?,
                    bq_sql::Parameter::Positional(index) => configured
                        .get(*index)
                        .ok_or_else(|| Error::Invalid("missing positional parameter".into()))?,
                };
                let raw = &param["parameterValue"]["value"];
                if raw.is_null() {
                    return Ok(duckdb::types::Value::Null);
                }
                let value = raw
                    .as_str()
                    .ok_or_else(|| Error::Invalid("invalid parameter value".into()))?;
                match param["parameterType"]["type"]
                    .as_str()
                    .unwrap_or("STRING")
                    .to_uppercase()
                    .as_str()
                {
                    "INT64" | "INTEGER" => value
                        .parse::<i64>()
                        .map(Into::into)
                        .map_err(|e| Error::Invalid(e.to_string())),
                    "FLOAT64" | "FLOAT" => value
                        .parse::<f64>()
                        .map(Into::into)
                        .map_err(|e| Error::Invalid(e.to_string())),
                    "BOOL" | "BOOLEAN" => value
                        .parse::<bool>()
                        .map(Into::into)
                        .map_err(|e| Error::Invalid(e.to_string())),
                    _ => Ok(value.to_owned().into()),
                }
            })
            .collect()
    }
    pub fn stream(
        &self,
        p: &str,
        sql: &str,
        config: &Value,
        mut consume: impl FnMut(arrow_array::RecordBatch) -> Result<()>,
    ) -> Result<()> {
        let default = config
            .pointer("/defaultDataset/datasetId")
            .and_then(Value::as_str);
        let (sql, params) =
            bq_sql::translate(p, default, sql).map_err(|e| Error::Invalid(e.into()))?;
        let values = Self::bind(&params, config)?;
        let db = self.lock()?.try_clone()?;
        let mut stmt = db.prepare(&sql)?;
        let batches = stmt.stream_arrow(duckdb::params_from_iter(values.iter()))?;
        let schema = batches.get_schema();
        let mut any = false;
        for batch in batches {
            any = true;
            consume(batch?)?;
        }
        if !any {
            consume(arrow_array::RecordBatch::new_empty(schema))?
        }
        Ok(())
    }
    pub fn query(&self, p: &str, sql: &str, config: &Value) -> Result<QueryResult> {
        let mut rows = Vec::new();
        let mut schema = json!({"fields":[]});
        let mut bytes = 0usize;
        self.stream(p, sql, config, |batch| {
            let fields: Vec<Value> = batch
                .schema()
                .fields()
                .iter()
                .map(|f| {
                    let typ = match f.data_type() {
                        arrow_schema::DataType::Boolean => "BOOLEAN",
                        arrow_schema::DataType::Int8
                        | arrow_schema::DataType::Int16
                        | arrow_schema::DataType::Int32
                        | arrow_schema::DataType::Int64 => "INTEGER",
                        arrow_schema::DataType::Float32 | arrow_schema::DataType::Float64 => {
                            "FLOAT"
                        }
                        arrow_schema::DataType::Date32 | arrow_schema::DataType::Date64 => "DATE",
                        arrow_schema::DataType::Timestamp(_, Some(_)) => "TIMESTAMP",
                        arrow_schema::DataType::Timestamp(_, None) => "DATETIME",
                        arrow_schema::DataType::Decimal128(_, _) => "NUMERIC",
                        arrow_schema::DataType::Binary | arrow_schema::DataType::LargeBinary => {
                            "BYTES"
                        }
                        _ => "STRING",
                    };
                    json!({"name":f.name(),"type":typ,"mode":"NULLABLE"})
                })
                .collect();
            schema = json!({"fields":fields});
            let mut writer: arrow_json::ArrayWriter<_> = arrow_json::WriterBuilder::new()
                .with_explicit_nulls(true)
                .build(Vec::new());
            let encoded_batch = json_batch(&batch)?;
            writer
                .write_batches(&[&encoded_batch])
                .map_err(|e| Error::Internal(e.to_string()))?;
            writer
                .finish()
                .map_err(|e| Error::Internal(e.to_string()))?;
            let encoded = writer.into_inner();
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
        let total_rows = rows.len() as u64;
        Ok(QueryResult {
            schema,
            rows,
            total_rows,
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
        self.get_table(p, d, t)?;
        let count = self.query(
            p,
            &format!("SELECT count(*) AS n FROM {}", tbl(p, d, t)),
            &json!({}),
        )?;
        let total = count.rows[0]["n"]
            .as_u64()
            .ok_or_else(|| Error::Internal("invalid row count".into()))?;
        let mut result = self.query(
            p,
            &format!("{} LIMIT {} OFFSET {}", table_sql(p, d, t)?, limit, offset),
            &json!({}),
        )?;
        result.total_rows = total;
        Ok(result)
    }
}

fn json_batch(batch: &arrow_array::RecordBatch) -> Result<arrow_array::RecordBatch> {
    use arrow_array::{
        BinaryArray, Decimal128Array, LargeBinaryArray, TimestampMicrosecondArray,
        TimestampMillisecondArray, TimestampNanosecondArray, TimestampSecondArray,
    };
    use arrow_schema::{DataType, TimeUnit};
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
            DataType::Decimal128(_, _) => {
                let a = array.as_any().downcast_ref::<Decimal128Array>().unwrap();
                Some(
                    (0..a.len())
                        .map(|i| (!a.is_null(i)).then(|| a.value_as_string(i)))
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
