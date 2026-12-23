use crate::{Engine, status, table};
use bq_api::google::cloud::bigquery::storage::v1 as api;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};
use tonic::Status;

const MAX_STREAMS: usize = 10_000;
const MAX_BUFFERED_BYTES: usize = 64 * 1024 * 1024;
#[derive(Default)]
struct State {
    streams: HashMap<String, Stream>,
    buffered_bytes: usize,
}
#[derive(Default)]
pub(crate) struct WriteStore {
    state: Mutex<State>,
}
impl State {
    fn stream_mut(&mut self, name: &str) -> Result<&mut Stream, Status> {
        self.streams
            .get_mut(name)
            .ok_or_else(|| Status::not_found("write stream not found"))
    }
}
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
        "NUMERIC" | "DECIMAL" => Type::Numeric,
        "BIGNUMERIC" | "BIGDECIMAL" => Type::Bignumeric,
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
impl WriteStore {
    pub(crate) fn create(
        &self,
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
        let mut state = self
            .state
            .lock()
            .map_err(|_| Status::internal("Internal error"))?;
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
    pub(crate) fn get(&self, engine: &Engine, name: &str) -> Result<api::WriteStream, Status> {
        if let Some(parent) = name
            .strip_suffix("/streams/_default")
            .or_else(|| name.strip_suffix("/_default"))
        {
            return Ok(api::WriteStream {
                name: name.into(),
                r#type: api::write_stream::Type::Committed as i32,
                table_schema: Some(table_schema(engine, parent)?),
                ..Default::default()
            });
        }
        self.state
            .lock()
            .map_err(|_| Status::internal("Internal error"))?
            .streams
            .get(name)
            .map(|s| s.info.clone())
            .ok_or_else(|| Status::not_found("write stream not found"))
    }
    pub(crate) fn append(
        &self,
        engine: &Engine,
        name: &str,
        offset: Option<i64>,
        rows: Vec<Value>,
    ) -> Result<Option<i64>, Status> {
        if let Some(parent) = name
            .strip_suffix("/streams/_default")
            .or_else(|| name.strip_suffix("/_default"))
        {
            if offset.is_some() {
                return Err(Status::invalid_argument(
                    "offset is not allowed for default stream",
                ));
            }
            let (p, d, t) = table(parent)?;
            engine.insert(p, d, t, &rows).map_err(status)?;
            return Ok(None);
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Status::internal("Internal error"))?;
        let used = state.buffered_bytes;
        let s = state.stream_mut(name)?;
        if s.finalized {
            return Err(storage_error(
                tonic::Code::FailedPrecondition,
                "write stream finalized",
                name,
                6,
            ));
        }
        if let Some(offset) = offset {
            if offset < s.offset {
                return Err(storage_error(
                    tonic::Code::AlreadyExists,
                    "offset already written",
                    name,
                    8,
                ));
            }
            if offset > s.offset {
                return Err(storage_error(
                    tonic::Code::OutOfRange,
                    "offset beyond end of stream",
                    name,
                    9,
                ));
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
    pub(crate) fn finalize(&self, name: &str) -> Result<api::FinalizeWriteStreamResponse, Status> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Status::internal("Internal error"))?;
        let s = state.stream_mut(name)?;
        s.finalized = true;
        Ok(api::FinalizeWriteStreamResponse {
            row_count: s.offset,
        })
    }
    pub(crate) fn commit(
        &self,
        engine: &Engine,
        parent: &str,
        names: &[String],
    ) -> Result<api::BatchCommitWriteStreamsResponse, Status> {
        let (p, d, t) = table(parent)?;
        if names.is_empty() {
            return Err(Status::invalid_argument("at least one stream is required"));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Status::internal("Internal error"))?;
        let mut unique = HashSet::new();
        let mut errors = Vec::new();
        for name in names {
            if !unique.insert(name) {
                return Err(Status::invalid_argument("duplicate stream"));
            }
            let (code, message) = match state.streams.get(name) {
                None => (3, "write stream not found"),
                Some(_) if name.rsplit_once("/streams/").map(|v| v.0) != Some(parent) => {
                    (5, "stream belongs to another table")
                }
                Some(s) if s.info.r#type != api::write_stream::Type::Pending as i32 => {
                    (4, "stream is not pending")
                }
                Some(s) if !s.finalized => (5, "stream is not finalized"),
                Some(_) => continue,
            };
            errors.push(api::StorageError {
                code,
                entity: name.clone(),
                error_message: message.into(),
            });
        }
        if !errors.is_empty() {
            return Ok(api::BatchCommitWriteStreamsResponse {
                commit_time: None,
                stream_errors: errors,
            });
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
            return Ok(commit_errors(names));
        }
        if names.iter().any(|name| state.streams[name].committed) {
            return Ok(commit_errors(
                &names
                    .iter()
                    .filter(|name| state.streams[*name].committed)
                    .cloned()
                    .collect::<Vec<_>>(),
            ));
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
}
fn commit_errors(names: &[String]) -> api::BatchCommitWriteStreamsResponse {
    api::BatchCommitWriteStreamsResponse {
        commit_time: None,
        stream_errors: names
            .iter()
            .map(|name| api::StorageError {
                code: 2,
                entity: name.clone(),
                error_message: "stream already committed".into(),
            })
            .collect(),
    }
}
impl WriteStore {
    pub(crate) fn flush(
        &self,
        engine: &Engine,
        name: &str,
        offset: i64,
    ) -> Result<api::FlushRowsResponse, Status> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Status::internal("Internal error"))?;
        let s = state.stream_mut(name)?;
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
}

fn storage_error(code: tonic::Code, message: &str, entity: &str, error_code: i32) -> Status {
    use prost::Message;
    let error = api::StorageError {
        code: error_code,
        entity: entity.into(),
        error_message: message.into(),
    };
    let details = bq_api::google::rpc::Status {
        code: code as i32,
        message: message.into(),
        details: vec![prost_types::Any {
            type_url: "type.googleapis.com/google.cloud.bigquery.storage.v1.StorageError".into(),
            value: error.encode_to_vec(),
        }],
    };
    Status::with_details(code, message.to_owned(), details.encode_to_vec().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tonic::Code;

    #[test]
    fn stream_errors_leave_buffered_rows_recoverable() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"name","type":"STRING"}]}})).unwrap();
        let writes = WriteStore::default();
        let parent = "projects/p/datasets/d/tables/t";
        let stream = writes
            .create(
                &engine,
                parent.into(),
                api::WriteStream {
                    r#type: api::write_stream::Type::Pending as i32,
                    ..Default::default()
                },
                1,
            )
            .unwrap()
            .name;
        writes
            .append(&engine, &stream, Some(0), vec![json!({"name":"a"})])
            .unwrap();
        assert_eq!(
            writes
                .append(&engine, &stream, Some(2), vec![])
                .unwrap_err()
                .code(),
            Code::OutOfRange
        );
        assert_eq!(
            writes
                .commit(&engine, parent, std::slice::from_ref(&stream))
                .unwrap()
                .stream_errors[0]
                .code,
            5
        );
        assert_eq!(
            writes.flush(&engine, &stream, 0).unwrap_err().code(),
            Code::FailedPrecondition
        );
        writes.finalize(&stream).unwrap();
        assert_eq!(
            writes
                .append(&engine, &stream, None, vec![])
                .unwrap_err()
                .code(),
            Code::FailedPrecondition
        );
        assert_eq!(
            writes
                .commit(&engine, parent, &[stream.clone(), stream.clone()])
                .unwrap_err()
                .code(),
            Code::InvalidArgument
        );
        writes.commit(&engine, parent, &[stream]).unwrap();
        assert_eq!(
            engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
            1
        );
    }
    #[test]
    fn buffered_flush_retries_and_recovers_from_insert_failure() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        let writes = WriteStore::default();
        let parent = "projects/p/datasets/d/tables/t";
        let stream = writes
            .create(
                &engine,
                parent.into(),
                api::WriteStream {
                    r#type: api::write_stream::Type::Buffered as i32,
                    ..Default::default()
                },
                1,
            )
            .unwrap()
            .name;
        writes
            .append(
                &engine,
                &stream,
                Some(0),
                vec![json!({"n":1}), json!({"n":2})],
            )
            .unwrap();
        assert_eq!(
            writes.flush(&engine, &stream, 2).unwrap_err().code(),
            Code::OutOfRange
        );
        writes.flush(&engine, &stream, 0).unwrap();
        writes.flush(&engine, &stream, 0).unwrap();
        assert_eq!(
            engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
            1
        );
        engine.delete_table("p", "d", "t").unwrap();
        assert_eq!(
            writes.flush(&engine, &stream, 1).unwrap_err().code(),
            Code::NotFound
        );
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        writes.flush(&engine, &stream, 1).unwrap();
        assert_eq!(
            engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
            1
        );
    }
    #[test]
    fn independently_committed_pending_streams_are_not_replayed() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        let writes = WriteStore::default();
        let parent = "projects/p/datasets/d/tables/t";
        let mut streams = Vec::new();
        for id in 1..=2 {
            let stream = writes
                .create(
                    &engine,
                    parent.into(),
                    api::WriteStream {
                        r#type: api::write_stream::Type::Pending as i32,
                        ..Default::default()
                    },
                    id,
                )
                .unwrap()
                .name;
            writes
                .append(&engine, &stream, Some(0), vec![json!({"n":id})])
                .unwrap();
            writes.finalize(&stream).unwrap();
            let result = writes
                .commit(&engine, parent, std::slice::from_ref(&stream))
                .unwrap();
            let retry = writes
                .commit(&engine, parent, std::slice::from_ref(&stream))
                .unwrap();
            assert_eq!(result.commit_time, retry.commit_time);
            streams.push(stream);
        }
        assert_eq!(
            engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
            2
        );
        assert_eq!(
            writes
                .commit(&engine, parent, &streams)
                .unwrap()
                .stream_errors[0]
                .code,
            2
        );
        assert_eq!(
            engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
            2
        );
    }
    #[test]
    fn schema_maps_types_modes_and_nested_fields() {
        use api::table_field_schema::{Mode, Type};
        for (name, typ) in [
            ("FLOAT", Type::Double),
            ("STRUCT", Type::Struct),
            ("BYTES", Type::Bytes),
            ("BOOL", Type::Bool),
            ("TIMESTAMP", Type::Timestamp),
            ("DATE", Type::Date),
            ("TIME", Type::Time),
            ("DATETIME", Type::Datetime),
            ("NUMERIC", Type::Numeric),
            ("BIGNUMERIC", Type::Bignumeric),
            ("JSON", Type::Json),
            ("unknown", Type::Unspecified),
        ] {
            assert_eq!(
                field_schema(&json!({"name":"f","type":name})).r#type,
                typ as i32
            );
        }
        let nested = field_schema(
            &json!({"name":"r","type":"RECORD","mode":"REPEATED","fields":[{"name":"x","type":"INT64","mode":"REQUIRED"}]}),
        );
        assert_eq!(nested.mode, Mode::Repeated as i32);
        assert_eq!(nested.fields[0].mode, Mode::Required as i32);
        assert_eq!(nested.fields[0].r#type, Type::Int64 as i32);
    }
    #[test]
    fn stream_creation_validates_type_and_capacity() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine
            .create_table(
                "p",
                "d",
                json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}}),
            )
            .unwrap();
        let writes = WriteStore::default();
        let parent = "projects/p/datasets/d/tables/t";
        for typ in [0, 999] {
            assert_eq!(
                writes
                    .create(
                        &engine,
                        parent.into(),
                        api::WriteStream {
                            r#type: typ,
                            ..Default::default()
                        },
                        1
                    )
                    .unwrap_err()
                    .code(),
                Code::InvalidArgument
            );
        }
        {
            let mut state = writes.state.lock().unwrap();
            for id in 0..MAX_STREAMS {
                state.streams.insert(
                    id.to_string(),
                    Stream {
                        info: api::WriteStream::default(),
                        rows: vec![],
                        bytes: 0,
                        offset: 0,
                        flushed: 0,
                        finalized: false,
                        committed: false,
                    },
                );
            }
        }
        assert_eq!(
            writes
                .create(
                    &engine,
                    parent.into(),
                    api::WriteStream {
                        r#type: api::write_stream::Type::Pending as i32,
                        ..Default::default()
                    },
                    MAX_STREAMS as u64
                )
                .unwrap_err()
                .code(),
            Code::ResourceExhausted
        );
        assert_eq!(
            writes
                .append(
                    &engine,
                    &format!("{parent}/streams/_default"),
                    Some(0),
                    vec![]
                )
                .unwrap_err()
                .code(),
            Code::InvalidArgument
        );
        assert_eq!(
            writes
                .append(&engine, "missing", None, vec![])
                .unwrap_err()
                .code(),
            Code::NotFound
        );
        assert_eq!(
            writes
                .commit(&engine, parent, &["missing".into()])
                .unwrap()
                .stream_errors[0]
                .code,
            3
        );
        assert_eq!(
            writes.flush(&engine, "missing", 0).unwrap_err().code(),
            Code::NotFound
        );
    }
}
