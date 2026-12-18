use crate::{Engine, status, table};
use bq_api::google::cloud::bigquery::storage::v1 as api;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use tonic::Status;

const MAX_STREAMS: usize = 10_000;
const MAX_BUFFERED_BYTES: usize = 64 * 1024 * 1024;
#[derive(Default)]
pub(crate) struct State {
    streams: HashMap<String, Stream>,
    buffered_bytes: usize,
}
pub(crate) type Writes = Arc<Mutex<State>>;
struct Stream {
    info: api::WriteStream,
    rows: Vec<Value>,
    bytes: usize,
    offset: i64,
    flushed: i64,
    finalized: bool,
    committed: bool,
}
fn timestamp() -> prost_types::Timestamp {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    prost_types::Timestamp {
        seconds: duration.as_secs() as i64,
        nanos: duration.subsec_nanos() as i32,
    }
}
fn field_schema(field: &Value) -> api::TableFieldSchema {
    use api::table_field_schema::{Mode, Type};
    let kind = match field["type"]
        .as_str()
        .unwrap_or("STRING")
        .to_ascii_uppercase()
        .as_str()
    {
        "STRING" => Type::String,
        "INTEGER" | "INT64" => Type::Int64,
        "FLOAT" | "FLOAT64" => Type::Double,
        "RECORD" | "STRUCT" => Type::Struct,
        "BYTES" => Type::Bytes,
        "BOOLEAN" | "BOOL" => Type::Bool,
        "TIMESTAMP" => Type::Timestamp,
        "DATE" => Type::Date,
        "TIME" => Type::Time,
        "DATETIME" => Type::Datetime,
        "NUMERIC" => Type::Numeric,
        "JSON" => Type::Json,
        _ => Type::Unspecified,
    };
    let mode = match field["mode"]
        .as_str()
        .unwrap_or("NULLABLE")
        .to_ascii_uppercase()
        .as_str()
    {
        "REPEATED" => Mode::Repeated,
        "REQUIRED" => Mode::Required,
        _ => Mode::Nullable,
    };
    api::TableFieldSchema {
        name: field["name"].as_str().unwrap_or_default().into(),
        r#type: kind as i32,
        mode: mode as i32,
        fields: field["fields"]
            .as_array()
            .map(|a| a.iter().map(field_schema).collect())
            .unwrap_or_default(),
        ..Default::default()
    }
}
fn table_schema(engine: &Engine, parent: &str) -> Result<api::TableSchema, Status> {
    let (p, d, t) = table(parent)?;
    let resource = engine.get_table(p, d, t).map_err(status)?;
    Ok(api::TableSchema {
        fields: resource["schema"]["fields"]
            .as_array()
            .map(|a| a.iter().map(field_schema).collect())
            .unwrap_or_default(),
    })
}
pub(crate) fn create(
    writes: &Writes,
    engine: &Engine,
    parent: String,
    mut info: api::WriteStream,
    id: u64,
) -> Result<api::WriteStream, Status> {
    info.table_schema = Some(table_schema(engine, &parent)?);
    let kind = api::write_stream::Type::try_from(info.r#type)
        .map_err(|_| Status::invalid_argument("invalid stream type"))?;
    if kind == api::write_stream::Type::Unspecified {
        return Err(Status::invalid_argument("missing stream type"));
    }
    let mut state = writes.lock().map_err(|_| Status::internal("write lock"))?;
    if state.streams.len() >= MAX_STREAMS {
        return Err(Status::resource_exhausted("too many write streams"));
    }
    info.name = format!("{parent}/streams/{id}");
    info.create_time = Some(timestamp());
    if kind == api::write_stream::Type::Committed {
        info.commit_time = info.create_time;
    }
    state.streams.insert(
        info.name.clone(),
        Stream {
            info: info.clone(),
            rows: Vec::new(),
            bytes: 0,
            offset: 0,
            flushed: 0,
            finalized: false,
            committed: false,
        },
    );
    Ok(info)
}
pub(crate) fn get(
    writes: &Writes,
    engine: &Engine,
    name: &str,
) -> Result<api::WriteStream, Status> {
    if let Some(parent) = name.strip_suffix("/streams/_default") {
        return Ok(api::WriteStream {
            name: name.into(),
            r#type: api::write_stream::Type::Committed as i32,
            table_schema: Some(table_schema(engine, parent)?),
            ..Default::default()
        });
    }
    writes
        .lock()
        .map_err(|_| Status::internal("write lock"))?
        .streams
        .get(name)
        .map(|s| s.info.clone())
        .ok_or_else(|| Status::not_found("write stream not found"))
}
pub(crate) fn append(
    writes: &Writes,
    engine: &Engine,
    name: &str,
    offset: Option<i64>,
    rows: Vec<Value>,
) -> Result<Option<i64>, Status> {
    if let Some(parent) = name.strip_suffix("/streams/_default") {
        if offset.is_some() {
            return Err(Status::invalid_argument(
                "offset is not allowed for default stream",
            ));
        }
        let (p, d, t) = table(parent)?;
        engine.insert(p, d, t, &rows).map_err(status)?;
        return Ok(None);
    }
    let mut state = writes.lock().map_err(|_| Status::internal("write lock"))?;
    let used = state.buffered_bytes;
    let s = state
        .streams
        .get_mut(name)
        .ok_or_else(|| Status::not_found("write stream not found"))?;
    if s.finalized {
        return Err(Status::failed_precondition("write stream finalized"));
    }
    if let Some(offset) = offset {
        if offset < s.offset {
            return Err(Status::already_exists("offset already written"));
        }
        if offset > s.offset {
            return Err(Status::out_of_range("offset beyond end of stream"));
        }
    }
    let first = s.offset;
    let next = first
        .checked_add(rows.len() as i64)
        .ok_or_else(|| Status::out_of_range("stream offset overflow"))?;
    if s.info.r#type == api::write_stream::Type::Committed as i32 {
        let parent = name.rsplit_once("/streams/").unwrap().0;
        let (p, d, t) = table(parent)?;
        engine.insert(p, d, t, &rows).map_err(status)?;
    } else {
        let added = rows.iter().map(|r| r.to_string().len()).sum::<usize>();
        if used.saturating_add(added) > MAX_BUFFERED_BYTES {
            return Err(Status::resource_exhausted("write buffer full"));
        }
        s.bytes += added;
        s.rows.extend(rows);
        state.buffered_bytes += added;
    }
    state.streams.get_mut(name).unwrap().offset = next;
    Ok(Some(first))
}
pub(crate) fn finalize(
    writes: &Writes,
    name: &str,
) -> Result<api::FinalizeWriteStreamResponse, Status> {
    let mut state = writes.lock().map_err(|_| Status::internal("write lock"))?;
    let s = state
        .streams
        .get_mut(name)
        .ok_or_else(|| Status::not_found("write stream not found"))?;
    s.finalized = true;
    Ok(api::FinalizeWriteStreamResponse {
        row_count: s.offset,
    })
}
pub(crate) fn commit(
    writes: &Writes,
    engine: &Engine,
    parent: &str,
    names: &[String],
) -> Result<api::BatchCommitWriteStreamsResponse, Status> {
    let (p, d, t) = table(parent)?;
    if names.is_empty() {
        return Err(Status::invalid_argument("at least one stream is required"));
    }
    let mut state = writes.lock().map_err(|_| Status::internal("write lock"))?;
    let mut unique = HashSet::new();
    for name in names {
        if !unique.insert(name) {
            return Err(Status::invalid_argument("duplicate stream"));
        }
        let s = state
            .streams
            .get(name)
            .ok_or_else(|| Status::not_found("write stream not found"))?;
        if name.rsplit_once("/streams/").map(|v| v.0) != Some(parent)
            || s.info.r#type != api::write_stream::Type::Pending as i32
            || !s.finalized
        {
            return Err(Status::failed_precondition(
                "streams must be finalized, pending, and uncommitted for this table",
            ));
        }
    }
    if names.iter().all(|name| state.streams[name].committed) {
        let time = state.streams[&names[0]].info.commit_time;
        if names
            .iter()
            .all(|name| state.streams[name].info.commit_time == time)
        {
            return Ok(api::BatchCommitWriteStreamsResponse {
                commit_time: time,
                stream_errors: Vec::new(),
            });
        }
        return Err(Status::failed_precondition(
            "streams were committed separately",
        ));
    }
    if names.iter().any(|name| state.streams[name].committed) {
        return Err(Status::failed_precondition("streams are already committed"));
    }
    engine
        .insert_iter(
            p,
            d,
            t,
            names
                .iter()
                .flat_map(|name| state.streams[name].rows.iter()),
        )
        .map_err(status)?;
    let time = timestamp();
    for name in names {
        let s = state.streams.get_mut(name).unwrap();
        s.rows.clear();
        let bytes = std::mem::take(&mut s.bytes);
        s.committed = true;
        s.info.commit_time = Some(time);
        state.buffered_bytes -= bytes;
    }
    Ok(api::BatchCommitWriteStreamsResponse {
        commit_time: Some(time),
        stream_errors: Vec::new(),
    })
}
pub(crate) fn flush(
    writes: &Writes,
    engine: &Engine,
    name: &str,
    offset: i64,
) -> Result<api::FlushRowsResponse, Status> {
    let mut state = writes.lock().map_err(|_| Status::internal("write lock"))?;
    let s = state
        .streams
        .get_mut(name)
        .ok_or_else(|| Status::not_found("write stream not found"))?;
    if s.info.r#type != api::write_stream::Type::Buffered as i32 {
        return Err(Status::failed_precondition("stream is not buffered"));
    }
    if offset < 0 || offset >= s.offset {
        return Err(Status::out_of_range("invalid flush offset"));
    }
    if offset >= s.flushed {
        let n = (offset + 1 - s.flushed) as usize;
        let parent = name.rsplit_once("/streams/").unwrap().0;
        let (p, d, t) = table(parent)?;
        engine.insert(p, d, t, &s.rows[..n]).map_err(status)?;
        let bytes = s.rows[..n]
            .iter()
            .map(|r| r.to_string().len())
            .sum::<usize>();
        s.rows.drain(..n);
        s.bytes -= bytes;
        s.flushed = offset + 1;
        state.buffered_bytes -= bytes;
    }
    Ok(api::FlushRowsResponse { offset })
}
