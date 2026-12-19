#![allow(clippy::result_large_err)]
mod write;

use bq_api::google::cloud::bigquery::storage::{v1 as api, v1beta2 as beta};
use bq_engine::Engine;
use futures_core::Stream;
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor};
use std::{
    collections::HashMap,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_stream::{
    StreamExt,
    wrappers::{ReceiverStream, TcpListenerStream},
};
use tonic::{Request, Response, Status};

const SESSION_LIFETIME: Duration = Duration::from_secs(21600);
const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;

struct Snapshot {
    batches: Vec<arrow_array::RecordBatch>,
    rows: usize,
    bytes: usize,
}
#[derive(Clone)]
struct ReadStream {
    project: String,
    sql: String,
    created: Instant,
    avro_schema: Option<String>,
    arrow_compression: Option<arrow_ipc::CompressionType>,
    picos: bool,
    response_compression: bool,
    job_schema: Option<api::read_rows_response::Schema>,
    snapshot: Option<Arc<Snapshot>>,
    start: usize,
    end: usize,
}
type Sessions = Arc<Mutex<HashMap<String, ReadStream>>>;

#[derive(Clone)]
struct Storage {
    engine: Engine,
    sessions: Sessions,
    writes: write::Writes,
    next: Arc<AtomicU64>,
    snapshot_slots: Arc<tokio::sync::Semaphore>,
}
type Result<T> = std::result::Result<Response<T>, Status>;
type StreamOf<T> = Pin<Box<dyn Stream<Item = std::result::Result<T, Status>> + Send>>;
static REQUEST_ID: AtomicU64 = AtomicU64::new(1);

struct Operation {
    name: &'static str,
    id: u64,
    started: Instant,
}
impl Operation {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            id: REQUEST_ID.fetch_add(1, Ordering::Relaxed),
            started: Instant::now(),
        }
    }
    fn finish(self, code: tonic::Code) {
        let elapsed_ms = self.started.elapsed().as_millis() as u64;
        match code {
            tonic::Code::Internal | tonic::Code::Unknown | tonic::Code::DataLoss => {
                tracing::error!(protocol = "grpc", operation = self.name, request_id = self.id, status = ?code, elapsed_ms, "storage request")
            }
            tonic::Code::Unavailable
            | tonic::Code::ResourceExhausted
            | tonic::Code::DeadlineExceeded
            | tonic::Code::Aborted => {
                tracing::warn!(protocol = "grpc", operation = self.name, request_id = self.id, status = ?code, elapsed_ms, "storage request")
            }
            _ => {
                tracing::debug!(protocol = "grpc", operation = self.name, request_id = self.id, status = ?code, elapsed_ms, "storage request")
            }
        }
    }
}
fn record_stream_status(current: &mut tonic::Code, next: tonic::Code) {
    let level = |code| match code {
        tonic::Code::Internal | tonic::Code::Unknown | tonic::Code::DataLoss => 2,
        tonic::Code::Unavailable
        | tonic::Code::ResourceExhausted
        | tonic::Code::DeadlineExceeded
        | tonic::Code::Aborted => 1,
        _ => 0,
    };
    if *current == tonic::Code::Ok || level(next) > level(*current) {
        *current = next;
    }
}
fn status(e: bq_engine::Error) -> Status {
    match e {
        bq_engine::Error::Invalid(s) | bq_engine::Error::InvalidQuery(s) => {
            Status::invalid_argument(s)
        }
        bq_engine::Error::NotFound(s) => Status::not_found(s),
        bq_engine::Error::Precondition(s) => tonic::Status::failed_precondition(s),
        bq_engine::Error::Conflict(s) => Status::already_exists(s),
        bq_engine::Error::Internal(_) | bq_engine::Error::Initialization(_) => {
            Status::internal("Internal error")
        }
    }
}
fn table(name: &str) -> std::result::Result<(&str, &str, &str), Status> {
    let parts: Vec<_> = name.split('/').collect();
    match parts.as_slice() {
        ["projects", p, "datasets", d, "tables", t]
            if !p.is_empty() && !d.is_empty() && !t.is_empty() =>
        {
            Ok((p, d, t))
        }
        _ => Err(Status::invalid_argument("invalid table name")),
    }
}
fn compress_rows(rows: &mut api::read_rows_response::Rows) -> i64 {
    let bytes = match rows {
        api::read_rows_response::Rows::AvroRows(rows) => &mut rows.serialized_binary_rows,
        api::read_rows_response::Rows::ArrowRecordBatch(rows) => &mut rows.serialized_record_batch,
    };
    #[cfg(feature = "compression")]
    {
        let compressed = lz4_flex::block::compress(bytes);
        if compressed.len() < bytes.len() {
            let size = bytes.len() as i64;
            *bytes = compressed;
            return size;
        }
    }
    let _ = bytes;
    -1
}

fn projection(
    fields: &[serde_json::Value],
    paths: &[&str],
    parent: &str,
) -> std::result::Result<String, Status> {
    let mut columns = Vec::new();
    let mut matched = 0;
    for field in fields {
        let name = field["name"]
            .as_str()
            .ok_or_else(|| Status::internal("missing field name"))?;
        let whole = paths.iter().any(|s| s.eq_ignore_ascii_case(name));
        let children: Vec<_> = paths
            .iter()
            .filter_map(|s| s.split_once('.'))
            .filter(|(first, _)| first.eq_ignore_ascii_case(name))
            .map(|(_, tail)| tail)
            .collect();
        if !whole && children.is_empty() {
            continue;
        }
        let key = googlesql::ident(name);
        let source = format!("{parent}{key}");
        let value = if whole {
            matched += 1;
            source
        } else {
            matched += children.len();
            let nested = field["fields"]
                .as_array()
                .ok_or_else(|| Status::invalid_argument("expected a record"))?;
            let repeated = field["mode"] == "REPEATED";
            let item = if repeated { "item" } else { &source };
            let children = projection(nested, &children, &format!("{item}."))?;
            let record = format!("IF({item} IS NULL, NULL, struct_pack({children}))");
            if repeated {
                format!("list_transform({source}, lambda item: {record})")
            } else {
                record
            }
        };
        columns.push(if parent.is_empty() {
            format!("{value} AS {key}")
        } else {
            format!("{key} := {value}")
        });
    }
    if matched != paths.len() {
        return Err(Status::invalid_argument("invalid selected fields"));
    }
    Ok(columns.join(", "))
}

impl Storage {
    async fn create_read_session(
        &self,
        request: Request<api::CreateReadSessionRequest>,
    ) -> Result<api::ReadSession> {
        let req = request.into_inner();
        let mut session = req
            .read_session
            .ok_or_else(|| Status::invalid_argument("missing read_session"))?;
        let avro_format = session.data_format == api::DataFormat::Avro as i32;
        if session.data_format != api::DataFormat::Arrow as i32 && !avro_format {
            return Err(Status::invalid_argument("unsupported read format"));
        }
        if avro_format && !cfg!(feature = "avro") {
            return Err(Status::unimplemented("Avro reads are disabled"));
        }
        let (p, d, t) = table(&session.table)?;
        let historical = session
            .table_modifiers
            .as_ref()
            .and_then(|m| m.snapshot_time.as_ref());
        let anonymous = if let Some(timestamp) = historical {
            if !(0..1_000_000_000).contains(&timestamp.nanos) {
                return Err(Status::invalid_argument("invalid snapshot timestamp"));
            }
            let nanos = timestamp
                .seconds
                .checked_mul(1_000_000_000)
                .and_then(|s| s.checked_add(i64::from(timestamp.nanos)))
                .ok_or_else(|| Status::invalid_argument("invalid snapshot timestamp"))?;
            Some(
                self.engine
                    .historical_snapshot(p, d, t, nanos)
                    .map_err(status)?
                    .ok_or_else(|| Status::unimplemented("historical snapshot unavailable"))?,
            )
        } else {
            self.engine.anonymous(p, d, t).map_err(status)?
        };
        let engine = self.engine.clone();
        let (project, dataset, table_name) = (p.to_owned(), d.to_owned(), t.to_owned());
        let resource = if let Some(result) = &anonymous {
            serde_json::json!({"schema": result.schema})
        } else {
            tokio::task::spawn_blocking(move || {
                engine
                    .get_table(&project, &dataset, &table_name)
                    .map_err(status)
            })
            .await
            .map_err(|_| Status::internal("Internal error"))??
        };
        let mut sql = bq_engine::table_sql(p, d, t).map_err(status)?;
        let partition_restriction = session.read_options.as_ref().is_some_and(|options| {
            bq_engine::Engine::uses_ingestion_partition(&options.row_restriction)
        });
        if partition_restriction {
            if anonymous.is_some()
                || !resource["timePartitioning"].is_object()
                || !resource["timePartitioning"]["field"].is_null()
            {
                return Err(Status::invalid_argument(
                    "ingestion partition pseudocolumn requires an ingestion-time partitioned table",
                ));
            }
            sql = self
                .engine
                .ingestion_partition_source(p, d, t)
                .map_err(status)?;
        }
        let mut sampled = false;
        let mut arrow_compression = None;
        let mut picos = false;
        let mut response_compression = false;
        let mut anonymous_sample = None;
        let mut anonymous_projection = None;
        if let Some(o) = &session.read_options {
            response_compression = match o.response_compression_codec.unwrap_or_default() {
                0 => false,
                2 => true,
                _ => {
                    return Err(Status::invalid_argument(
                        "invalid response compression codec",
                    ));
                }
            };
            use api::read_session::table_read_options::OutputFormatSerializationOptions;
            match o.output_format_serialization_options {
                Some(OutputFormatSerializationOptions::ArrowSerializationOptions(options))
                    if !avro_format =>
                {
                    arrow_compression = match options.buffer_compression {
                        0 => None,
                        1 => Some(arrow_ipc::CompressionType::LZ4_FRAME),
                        2 => Some(arrow_ipc::CompressionType::ZSTD),
                        _ => {
                            return Err(Status::invalid_argument(
                                "invalid Arrow compression codec",
                            ));
                        }
                    };
                    match options.picos_timestamp_precision {
                        0 | 1 => {}
                        2 => return Err(Status::unimplemented("nanosecond timestamp precision")),
                        3 => picos = true,
                        _ => {
                            return Err(Status::invalid_argument("invalid timestamp precision"));
                        }
                    }
                }
                Some(OutputFormatSerializationOptions::AvroSerializationOptions(options))
                    if avro_format =>
                {
                    if options.enable_display_name_attribute {
                        return Err(Status::unimplemented("Avro serialization options"));
                    }
                    match options.picos_timestamp_precision {
                        0 | 1 => {}
                        2 | 3 => return Err(Status::unimplemented("timestamp precision")),
                        _ => {
                            return Err(Status::invalid_argument("invalid timestamp precision"));
                        }
                    }
                }
                Some(_) => {
                    return Err(Status::invalid_argument(
                        "serialization options do not match read format",
                    ));
                }
                None => {}
            }
            if response_compression && arrow_compression.is_some() {
                return Err(Status::invalid_argument(
                    "cannot combine response and Arrow compression",
                ));
            }
            if !cfg!(feature = "compression")
                && (response_compression || arrow_compression.is_some())
            {
                return Err(Status::unimplemented(
                    "Storage Read compression is disabled",
                ));
            }
            if !o.selected_fields.is_empty() {
                let fields = resource["schema"]["fields"]
                    .as_array()
                    .ok_or_else(|| Status::internal("missing table schema"))?;
                let paths = o
                    .selected_fields
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                let columns = projection(fields, &paths, "")?;
                if anonymous.is_some() {
                    if paths.iter().any(|path| path.contains('.')) {
                        return Err(Status::unimplemented(
                            "nested selected fields for query results",
                        ));
                    }
                    anonymous_projection = Some(
                        fields
                            .iter()
                            .enumerate()
                            .filter_map(|(i, field)| {
                                field["name"]
                                    .as_str()
                                    .filter(|name| {
                                        paths.iter().any(|path| path.eq_ignore_ascii_case(name))
                                    })
                                    .map(|_| i)
                            })
                            .collect::<Vec<_>>(),
                    );
                }
                let prefix = if partition_restriction {
                    "SELECT * EXCLUDE (_PARTITIONTIME, _PARTITIONDATE)"
                } else {
                    "SELECT *"
                };
                sql = sql.replacen(prefix, &format!("SELECT {columns}"), 1);
            }
            if let Some(percent) = o.sample_percentage {
                if !(0.0..=100.0).contains(&percent) {
                    return Err(Status::invalid_argument("invalid sampling percentage"));
                }
                sampled = percent < 100.0;
                if sampled && anonymous.is_some() {
                    anonymous_sample = Some(percent);
                }
                sql.push_str(&format!(" TABLESAMPLE SYSTEM ({percent} PERCENT)"));
            }
            if !o.row_restriction.is_empty() {
                if anonymous.is_some() {
                    return Err(Status::unimplemented("row restrictions on query results"));
                }
                if o.row_restriction.contains(';') {
                    return Err(Status::invalid_argument("invalid row restriction"));
                }
                let (restriction, params) = googlesql::translate(p, None, &o.row_restriction)
                    .map_err(|_| Status::invalid_argument("invalid row restriction"))?;
                if !params.is_empty() {
                    return Err(Status::invalid_argument(
                        "parameters are not allowed in row restrictions",
                    ));
                }
                sql.push_str(" WHERE ");
                sql.push_str(&restriction);
            }
        }
        if req.max_stream_count < 0
            || req.preferred_min_stream_count < 0
            || (req.max_stream_count > 0 && req.preferred_min_stream_count > req.max_stream_count)
        {
            return Err(Status::invalid_argument("invalid stream count"));
        }
        let _permit = self
            .snapshot_slots
            .acquire()
            .await
            .map_err(|_| Status::unavailable("snapshot unavailable"))?;
        let engine = self.engine.clone();
        let project = p.to_owned();
        let query = sql.clone();
        let is_anonymous = anonymous.is_some();
        let (schema, avro_schema, snapshot) = if let Some(result) = anonymous {
            tokio::task::spawn_blocking(move || {
                let mut batches = if let Some(indices) = anonymous_projection {
                    result
                        .batches
                        .iter()
                        .map(|batch| {
                            batch
                                .project(&indices)
                                .map_err(|_| Status::internal("Internal error"))
                        })
                        .collect::<std::result::Result<Vec<_>, _>>()?
                } else {
                    result.batches.clone()
                };
                if let Some(percent) = anonymous_sample {
                    use rand::Rng;
                    let mut rng = rand::rng();
                    batches = batches
                        .iter()
                        .map(|batch| {
                            let mask = arrow_array::BooleanArray::from_iter(
                                (0..batch.num_rows())
                                    .map(|_| rng.random::<f64>() * 100.0 < percent),
                            );
                            arrow_select::filter::filter_record_batch(batch, &mask)
                                .map_err(|_| Status::internal("Internal error"))
                        })
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                }
                let rows = batches.iter().map(|batch| batch.num_rows()).sum();
                let first = batches
                    .first()
                    .ok_or_else(|| Status::internal("Internal error"))?;
                #[allow(unused_mut)]
                let mut avro_schema = None;
                #[cfg(feature = "avro")]
                if avro_format {
                    avro_schema = Some(
                        serde_json::to_string(
                            &bq_export::avro::schema(&first.schema()).map_err(status)?,
                        )
                        .map_err(|_| Status::internal("Internal error"))?,
                    );
                }
                let schema_batch = if avro_format {
                    first.clone()
                } else {
                    bq_engine::external_arrow_batch_with_precision(first, picos).map_err(status)?
                };
                let schema = bq_engine::ipc::schema(&schema_batch)
                    .map_err(|_| Status::internal("Internal error"))?;
                let bytes = batches
                    .iter()
                    .map(|batch| batch.get_array_memory_size())
                    .sum();
                Ok::<_, Status>((
                    schema,
                    avro_schema,
                    Some(Arc::new(Snapshot {
                        rows,
                        batches,
                        bytes,
                    })),
                ))
            })
            .await
            .map_err(|_| Status::internal("Internal error"))??
        } else {
            tokio::task::spawn_blocking(move || {
                let mut schema = None;
                #[allow(unused_mut)]
                let mut avro_schema = None;
                let mut batches = Vec::new();
                let mut bytes = 0usize;
                let mut rows = 0usize;
                let mut exceeded = false;
                let result =
                    engine.stream_native(&project, &query, &serde_json::json!({}), |batch| {
                        if schema.is_none() {
                            #[cfg(feature = "avro")]
                            if avro_format {
                                avro_schema = Some(
                                    serde_json::to_string(&bq_export::avro::schema(
                                        &batch.schema(),
                                    )?)
                                    .map_err(|e| bq_engine::Error::Internal(e.to_string()))?,
                                );
                            }
                            let schema_batch = if avro_format {
                                batch.clone()
                            } else {
                                bq_engine::external_arrow_batch_with_precision(&batch, picos)?
                            };
                            schema = Some(
                                bq_engine::ipc::schema(&schema_batch)
                                    .map_err(|_| Status::internal("Internal error"))
                                    .map_err(|e| bq_engine::Error::Internal(e.to_string()))?,
                            );
                        }
                        bytes = bytes.saturating_add(batch.get_array_memory_size());
                        if bytes > MAX_SNAPSHOT_BYTES {
                            exceeded = true;
                            return Err(bq_engine::Error::Internal(
                                "snapshot limit exceeded".into(),
                            ));
                        }
                        rows = rows.saturating_add(batch.num_rows());
                        batches.push(batch);
                        Ok(())
                    });
                if !exceeded {
                    result.map_err(status)?;
                }
                Ok::<_, Status>((
                    schema.unwrap_or_default(),
                    avro_schema,
                    (!exceeded).then(|| {
                        Arc::new(Snapshot {
                            batches,
                            rows,
                            bytes,
                        })
                    }),
                ))
            })
            .await
            .map_err(|_| Status::internal("Internal error"))??
        };
        let created = Instant::now();
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| Status::internal("Internal error"))?;
        sessions.retain(|_, v| v.created.elapsed() < SESSION_LIFETIME);
        let mut unique = std::collections::HashSet::new();
        let occupied = sessions
            .values()
            .filter_map(|v| v.snapshot.as_ref())
            .filter(|v| unique.insert(Arc::as_ptr(v) as usize))
            .map(|v| v.bytes)
            .sum::<usize>();
        if is_anonymous
            && snapshot
                .as_ref()
                .is_some_and(|v| occupied.saturating_add(v.bytes) > MAX_SNAPSHOT_BYTES)
        {
            return Err(Status::resource_exhausted("snapshot budget exceeded"));
        }
        let snapshot = snapshot.filter(|v| occupied.saturating_add(v.bytes) <= MAX_SNAPSHOT_BYTES);
        if sampled && snapshot.is_none() {
            return Err(Status::resource_exhausted("sample exceeds snapshot budget"));
        }
        let count = if let Some(snapshot) = &snapshot {
            (req.max_stream_count.max(1) as usize)
                .min(32)
                .min(snapshot.rows.max(1))
        } else {
            1
        };
        if sessions.len().saturating_add(count) > 10000 {
            return Err(Status::resource_exhausted("too many sessions"));
        }
        let session_name = format!(
            "{}/locations/us/sessions/{}",
            req.parent,
            self.next.fetch_add(1, Ordering::Relaxed)
        );
        let total = snapshot.as_ref().map_or(0, |s| s.rows);
        session.streams = (0..count)
            .map(|index| {
                let name = format!("{session_name}/streams/{index}");
                sessions.insert(
                    name.clone(),
                    ReadStream {
                        project: p.to_owned(),
                        sql: sql.clone(),
                        created,
                        avro_schema: avro_schema.clone(),
                        arrow_compression,
                        picos,
                        response_compression,
                        job_schema: Some(if let Some(schema) = &avro_schema {
                            api::read_rows_response::Schema::AvroSchema(api::AvroSchema {
                                schema: schema.clone(),
                            })
                        } else {
                            api::read_rows_response::Schema::ArrowSchema(api::ArrowSchema {
                                serialized_schema: schema.clone(),
                            })
                        }),
                        snapshot: snapshot.clone(),
                        start: total * index / count,
                        end: total * (index + 1) / count,
                    },
                );
                api::ReadStream { name }
            })
            .collect();
        session.name = session_name;
        session.estimated_row_count = total as i64;
        let expires = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            + SESSION_LIFETIME;
        session.expire_time = Some(prost_types::Timestamp {
            seconds: expires.as_secs() as i64,
            nanos: expires.subsec_nanos() as i32,
        });
        session.schema = Some(if let Some(schema) = avro_schema {
            api::read_session::Schema::AvroSchema(api::AvroSchema { schema })
        } else {
            api::read_session::Schema::ArrowSchema(api::ArrowSchema {
                serialized_schema: schema,
            })
        });
        Ok(Response::new(session))
    }
    async fn read_rows(
        &self,
        request: Request<api::ReadRowsRequest>,
    ) -> Result<StreamOf<api::ReadRowsResponse>> {
        let operation = Operation::new("read_rows");
        let req = request.into_inner();
        let stream = (|| -> std::result::Result<ReadStream, Status> {
            if req.offset < 0 {
                return Err(Status::invalid_argument("negative offset"));
            }
            let parts: Vec<_> = req.read_stream.split('/').collect();
            if let [
                "projects",
                project,
                "locations",
                _,
                "jobs",
                job,
                "streams",
                "_default",
            ] = parts.as_slice()
            {
                let result = self
                    .engine
                    .anonymous(project, &format!("_anon_{job}"), "result")
                    .map_err(status)?
                    .ok_or_else(|| Status::not_found("stream not found"))?;
                let (compression, picos) = match req.output_format_serialization_options {
                    Some(api::read_rows_request::OutputFormatSerializationOptions::ArrowSerializationOptions(o)) => {
                        let compression = match o.buffer_compression {
                            0 => None, 1 => Some(arrow_ipc::CompressionType::LZ4_FRAME), 2 => Some(arrow_ipc::CompressionType::ZSTD),
                            _ => return Err(Status::invalid_argument("invalid Arrow compression codec")),
                        };
                        let picos = match o.picos_timestamp_precision {
                            0 | 1 => false, 2 => return Err(Status::unimplemented("nanosecond timestamp precision")), 3 => true,
                            _ => return Err(Status::invalid_argument("invalid timestamp precision")),
                        };
                        (compression, picos)
                    },
                    None => (None, false),
                };
                let batch = result
                    .batches
                    .first()
                    .ok_or_else(|| Status::not_found("empty query result"))?;
                let batch =
                    bq_engine::external_arrow_batch_with_precision(batch, picos).map_err(status)?;
                let schema = bq_engine::ipc::schema(&batch).map_err(status)?;
                return Ok(ReadStream {
                    project: project.to_string(),
                    sql: String::new(),
                    created: Instant::now(),
                    avro_schema: None,
                    arrow_compression: compression,
                    picos,
                    response_compression: false,
                    job_schema: Some(api::read_rows_response::Schema::ArrowSchema(
                        api::ArrowSchema {
                            serialized_schema: schema,
                        },
                    )),
                    snapshot: Some(Arc::new(Snapshot {
                        batches: result.batches.clone(),
                        rows: result.total_rows,
                        bytes: 0,
                    })),
                    start: 0,
                    end: result.total_rows,
                });
            }
            let stream = self
                .sessions
                .lock()
                .map_err(|_| Status::internal("Internal error"))?
                .get(&req.read_stream)
                .cloned()
                .ok_or_else(|| Status::not_found("stream not found"))?;
            if stream.created.elapsed() >= SESSION_LIFETIME {
                return Err(Status::not_found("stream expired"));
            }
            Ok(stream)
        })();
        let stream = match stream {
            Ok(stream) => stream,
            Err(error) => {
                operation.finish(error.code());
                return Err(error);
            }
        };
        let engine = self.engine.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        tokio::task::spawn_blocking(move || {
            let avro_schema = stream.avro_schema.clone();
            let mut job_schema = stream.job_schema.clone();
            let mut skip = req.offset as usize;
            let mut remaining = stream
                .snapshot
                .as_ref()
                .map(|_| stream.end.saturating_sub(stream.start));
            let mut prefix = stream.start;
            let mut consume = |batch: arrow_array::RecordBatch| -> bq_engine::Result<()> {
                let n = prefix.min(batch.num_rows());
                prefix -= n;
                let batch = batch.slice(n, batch.num_rows() - n);
                let take = remaining.map_or(batch.num_rows(), |left| left.min(batch.num_rows()));
                if let Some(left) = &mut remaining {
                    *left -= take;
                }
                let batch = batch.slice(0, take);
                let n = skip.min(batch.num_rows());
                skip -= n;
                let batch = batch.slice(n, batch.num_rows() - n);
                if batch.num_rows() == 0 {
                    return Ok(());
                }
                let mut rows = if let Some(ref schema) = avro_schema {
                    #[cfg(feature = "avro")]
                    {
                        api::read_rows_response::Rows::AvroRows(api::AvroRows {
                            serialized_binary_rows: bq_export::avro::encode(&batch, schema)?,
                            ..Default::default()
                        })
                    }
                    #[cfg(not(feature = "avro"))]
                    {
                        let _ = schema;
                        return Err(bq_engine::Error::Internal("Avro disabled".into()));
                    }
                } else {
                    let batch =
                        bq_engine::external_arrow_batch_with_precision(&batch, stream.picos)?;
                    let bytes = bq_engine::ipc::batch(&batch, stream.arrow_compression)
                        .map_err(|_| Status::internal("Internal error"))
                        .map_err(|e| bq_engine::Error::Internal(e.to_string()))?;
                    #[allow(deprecated)]
                    api::read_rows_response::Rows::ArrowRecordBatch(api::ArrowRecordBatch {
                        serialized_record_batch: bytes,
                        row_count: batch.num_rows() as i64,
                    })
                };
                let uncompressed_byte_size = stream
                    .response_compression
                    .then(|| compress_rows(&mut rows));
                let response = api::ReadRowsResponse {
                    rows: Some(rows),
                    uncompressed_byte_size,
                    row_count: batch.num_rows() as i64,
                    schema: job_schema.take(),
                    ..Default::default()
                };
                tx.blocking_send(Ok(response))
                    .map_err(|_| bq_engine::Error::Internal("reader disconnected".into()))?;
                Ok(())
            };
            let result = if let Some(snapshot) = &stream.snapshot {
                snapshot
                    .batches
                    .iter()
                    .try_for_each(|batch| consume(batch.clone()))
            } else {
                engine.stream_native(
                    &stream.project,
                    &stream.sql,
                    &serde_json::json!({}),
                    consume,
                )
            };
            if result.is_ok()
                && let Some(schema) = job_schema.take()
            {
                let empty_response = (|| -> std::result::Result<_, Status> {
                    let rows = match &schema {
                        api::read_rows_response::Schema::ArrowSchema(arrow) => {
                            let mut bytes = arrow.serialized_schema.clone();
                            bytes.extend_from_slice(&[255, 255, 255, 255, 0, 0, 0, 0]);
                            let reader = arrow_ipc::reader::StreamReader::try_new(
                                std::io::Cursor::new(bytes),
                                None,
                            )
                            .map_err(|_| Status::internal("Invalid Arrow schema"))?;
                            let batch = arrow_array::RecordBatch::new_empty(reader.schema());
                            let serialized_record_batch =
                                bq_engine::ipc::batch(&batch, stream.arrow_compression)
                                    .map_err(status)?;
                            api::read_rows_response::Rows::ArrowRecordBatch(api::ArrowRecordBatch {
                                serialized_record_batch,
                                ..Default::default()
                            })
                        }
                        api::read_rows_response::Schema::AvroSchema(_) => {
                            api::read_rows_response::Rows::AvroRows(api::AvroRows::default())
                        }
                    };
                    Ok(api::ReadRowsResponse {
                        schema: Some(schema),
                        rows: Some(rows),
                        ..Default::default()
                    })
                })();
                let _ = tx.blocking_send(empty_response);
            }
            let code = match result {
                Ok(()) => tonic::Code::Ok,
                Err(_) if tx.is_closed() => tonic::Code::Cancelled,
                Err(e) => {
                    let error = status(e);
                    let code = error.code();
                    let _ = tx.blocking_send(Err(error));
                    code
                }
            };
            operation.finish(code);
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(rx))))
    }
    async fn split_read_stream(
        &self,
        request: Request<api::SplitReadStreamRequest>,
    ) -> Result<api::SplitReadStreamResponse> {
        let req = request.into_inner();
        if !req.fraction.is_finite() || !(0.0..1.0).contains(&req.fraction) || req.fraction == 0.0 {
            return Err(Status::invalid_argument(
                "fraction must be between zero and one",
            ));
        }
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| Status::internal("Internal error"))?;
        sessions.retain(|_, s| s.created.elapsed() < SESSION_LIFETIME);
        let original = sessions
            .get(&req.name)
            .cloned()
            .ok_or_else(|| Status::not_found("stream not found"))?;
        let length = original.end.saturating_sub(original.start);
        if original.snapshot.is_none() || length < 2 {
            return Ok(Response::new(api::SplitReadStreamResponse::default()));
        }
        if sessions.len() + 2 > 10000 {
            return Err(Status::resource_exhausted("too many sessions"));
        }
        let pivot = original.start + ((length as f64 * req.fraction) as usize).clamp(1, length - 1);
        let prefix = req
            .name
            .rsplit_once("/streams/")
            .ok_or_else(|| Status::invalid_argument("invalid stream name"))?
            .0;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let primary = format!("{prefix}/streams/split_{id}_0");
        let remainder = format!("{prefix}/streams/split_{id}_1");
        let mut left = original.clone();
        left.end = pivot;
        let mut right = original;
        right.start = pivot;
        sessions.insert(primary.clone(), left);
        sessions.insert(remainder.clone(), right);
        Ok(Response::new(api::SplitReadStreamResponse {
            primary_stream: Some(api::ReadStream { name: primary }),
            remainder_stream: Some(api::ReadStream { name: remainder }),
        }))
    }
}
fn descriptor(schema: api::ProtoSchema) -> std::result::Result<MessageDescriptor, Status> {
    let proto = schema
        .proto_descriptor
        .ok_or_else(|| Status::invalid_argument("missing proto descriptor"))?;
    let name = proto
        .name
        .clone()
        .ok_or_else(|| Status::invalid_argument("missing message name"))?;
    let file = prost_types::FileDescriptorProto {
        name: Some("writer.proto".into()),
        syntax: Some("proto2".into()),
        message_type: vec![proto],
        ..Default::default()
    };
    let pool = DescriptorPool::from_file_descriptor_set(prost_types::FileDescriptorSet {
        file: vec![file],
    })
    .map_err(|_| Status::invalid_argument("invalid input data"))?;
    pool.get_message_by_name(&name)
        .ok_or_else(|| Status::invalid_argument("message descriptor not found"))
}
fn decode_proto(
    data: api::append_rows_request::ProtoData,
    schema: &mut Option<MessageDescriptor>,
    row_errors: &mut Vec<api::RowError>,
) -> std::result::Result<Vec<serde_json::Value>, Status> {
    if let Some(writer) = data.writer_schema {
        *schema = Some(descriptor(writer)?);
    }
    let schema = schema
        .as_ref()
        .ok_or_else(|| Status::invalid_argument("missing writer schema"))?;
    let rows = data
        .rows
        .ok_or_else(|| Status::invalid_argument("missing rows"))?;
    let mut decoded = Vec::with_capacity(rows.serialized_rows.len());
    for (index, row) in rows.serialized_rows.into_iter().enumerate() {
        match DynamicMessage::decode(schema.clone(), row.as_slice()) {
            Ok(message) => decoded.push(
                message
                    .serialize_with_options(
                        serde_json::value::Serializer,
                        &prost_reflect::SerializeOptions::new().use_proto_field_name(true),
                    )
                    .map_err(|_| Status::invalid_argument("invalid row"))?,
            ),
            Err(_) => row_errors.push(api::RowError {
                index: index as i64,
                code: 1,
                message: "invalid serialized row".into(),
            }),
        }
    }
    if !row_errors.is_empty() {
        return Err(Status::invalid_argument("invalid serialized rows"));
    }
    Ok(decoded)
}
fn decode_arrow(
    data: api::append_rows_request::ArrowData,
    schema: &mut Option<Vec<u8>>,
) -> std::result::Result<Vec<arrow_array::RecordBatch>, Status> {
    if let Some(writer) = data.writer_schema {
        *schema = Some(writer.serialized_schema);
    }
    let mut bytes = schema
        .clone()
        .ok_or_else(|| Status::invalid_argument("missing Arrow schema"))?;
    bytes.extend(
        data.rows
            .ok_or_else(|| Status::invalid_argument("missing rows"))?
            .serialized_record_batch,
    );
    bytes.extend([255, 255, 255, 255, 0, 0, 0, 0]);
    let reader = arrow_ipc::reader::StreamReader::try_new(std::io::Cursor::new(bytes), None)
        .map_err(|_| Status::invalid_argument("invalid input data"))?;
    reader
        .map(|batch| batch.map_err(|_| Status::invalid_argument("invalid Arrow data")))
        .collect()
}
fn append(
    storage: &Storage,
    stream: &str,
    request: api::AppendRowsRequest,
    schema: &mut Option<MessageDescriptor>,
    arrow_schema: &mut Option<Vec<u8>>,
    row_errors: &mut Vec<api::RowError>,
) -> std::result::Result<Option<i64>, Status> {
    let offset = request.offset;
    let rows = match request.rows {
        Some(api::append_rows_request::Rows::ProtoRows(data)) => {
            decode_proto(data, schema, row_errors)?
        }
        Some(api::append_rows_request::Rows::ArrowRows(data)) => {
            let batches = decode_arrow(data, arrow_schema)?;
            let mut writer = bq_engine::json_rows_writer();
            for batch in batches {
                writer
                    .write(&batch)
                    .map_err(|_| Status::invalid_argument("invalid input data"))?;
            }
            writer
                .finish()
                .map_err(|_| Status::invalid_argument("invalid input data"))?;
            serde_json::from_slice(&writer.into_inner())
                .map_err(|_| Status::invalid_argument("invalid input data"))?
        }
        None => return Err(Status::invalid_argument("missing rows")),
    };
    let target = write::get(&storage.writes, &storage.engine, stream)?;
    let fields = &target
        .table_schema
        .ok_or_else(|| Status::internal("Internal error"))?
        .fields;
    for (index, row) in rows.iter().enumerate() {
        if let Err(message) = validate_record(row, fields) {
            row_errors.push(api::RowError {
                index: index as i64,
                code: 1,
                message,
            });
        }
    }
    if !row_errors.is_empty() {
        return Err(Status::invalid_argument("invalid rows"));
    }
    write::append(&storage.writes, &storage.engine, stream, offset, rows)
}
fn validate_record(
    row: &serde_json::Value,
    fields: &[api::TableFieldSchema],
) -> std::result::Result<(), String> {
    use api::table_field_schema::{Mode, Type};
    let object = row.as_object().ok_or("expected record")?;
    for name in object.keys() {
        if !fields.iter().any(|field| field.name == *name) {
            return Err(format!("unknown field: {name}"));
        }
    }
    for field in fields {
        let value = object.get(&field.name).unwrap_or(&serde_json::Value::Null);
        if value.is_null() {
            if field.mode == Mode::Required as i32 {
                return Err(format!("missing required field: {}", field.name));
            }
            continue;
        }
        let values: &[serde_json::Value] = if field.mode == Mode::Repeated as i32 {
            value
                .as_array()
                .ok_or_else(|| format!("expected array: {}", field.name))?
        } else {
            std::slice::from_ref(value)
        };
        for value in values {
            let valid = match Type::try_from(field.r#type).unwrap_or(Type::Unspecified) {
                Type::Struct => validate_record(value, &field.fields).is_ok(),
                Type::String | Type::Bytes | Type::Json => value.is_string(),
                Type::Int64 => {
                    value.as_i64().is_some()
                        || value.as_str().is_some_and(|s| s.parse::<i64>().is_ok())
                }
                Type::Double => {
                    value.is_number() || value.as_str().is_some_and(|s| s.parse::<f64>().is_ok())
                }
                Type::Bool => value.is_boolean(),
                Type::Numeric | Type::Bignumeric => value.is_number() || value.is_string(),
                Type::Timestamp | Type::Date | Type::Time | Type::Datetime => {
                    value.is_number() || value.is_string()
                }
                _ => true,
            };
            if !valid {
                return Err(format!("invalid field: {}", field.name));
            }
        }
    }
    Ok(())
}
impl Storage {
    async fn create_write_stream(
        &self,
        request: Request<api::CreateWriteStreamRequest>,
    ) -> Result<api::WriteStream> {
        let req = request.into_inner();
        let info = req
            .write_stream
            .ok_or_else(|| Status::invalid_argument("missing write_stream"))?;
        let storage = self.clone();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let result = tokio::task::spawn_blocking(move || {
            write::create(&storage.writes, &storage.engine, req.parent, info, id)
        })
        .await
        .map_err(|_| Status::internal("Internal error"))??;
        Ok(Response::new(result))
    }
    async fn append_rows(
        &self,
        request: Request<tonic::Streaming<api::AppendRowsRequest>>,
    ) -> Result<StreamOf<api::AppendRowsResponse>> {
        let mut input = request.into_inner();
        let storage = self.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        let operation = Operation::new("append_rows");
        tokio::spawn(async move {
            let mut code = tonic::Code::Ok;
            let mut stream = String::new();
            let mut schema: Option<MessageDescriptor> = None;
            let mut arrow_schema: Option<Vec<u8>> = None;
            loop {
                let request = match input.message().await {
                    Ok(Some(r)) => r,
                    Ok(None) => break,
                    Err(e) => {
                        record_stream_status(&mut code, e.code());
                        let _ = tx.send(Err(e)).await;
                        break;
                    }
                };
                if !request.write_stream.is_empty() {
                    stream = request.write_stream.clone();
                }
                if stream.is_empty() {
                    record_stream_status(&mut code, tonic::Code::InvalidArgument);
                    let response = api::AppendRowsResponse {
                        response: Some(api::append_rows_response::Response::Error(
                            bq_api::google::rpc::Status {
                                code: tonic::Code::InvalidArgument as i32,
                                message: "write_stream required".into(),
                                details: vec![],
                            },
                        )),
                        ..Default::default()
                    };
                    if tx.send(Ok(response)).await.is_err() {
                        break;
                    }
                    continue;
                }
                let target_stream = stream.clone();
                let storage = storage.clone();
                let worker = tokio::task::spawn_blocking(move || {
                    let mut row_errors = Vec::new();
                    let result = append(
                        &storage,
                        &target_stream,
                        request,
                        &mut schema,
                        &mut arrow_schema,
                        &mut row_errors,
                    );
                    (result, schema, arrow_schema, row_errors)
                })
                .await;
                let (result, row_errors) = match worker {
                    Ok((result, updated_schema, updated_arrow_schema, row_errors)) => {
                        schema = updated_schema;
                        arrow_schema = updated_arrow_schema;
                        (result, row_errors)
                    }
                    Err(_) => {
                        code = tonic::Code::Internal;
                        let _ = tx.send(Err(Status::internal("Internal error"))).await;
                        break;
                    }
                };
                let response = match result {
                    Ok(offset) => api::AppendRowsResponse {
                        response: Some(api::append_rows_response::Response::AppendResult(
                            api::append_rows_response::AppendResult { offset },
                        )),
                        write_stream: stream.clone(),
                        ..Default::default()
                    },
                    Err(e) => {
                        record_stream_status(&mut code, e.code());
                        api::AppendRowsResponse {
                            response: Some(api::append_rows_response::Response::Error(
                                bq_api::google::rpc::Status {
                                    code: e.code() as i32,
                                    message: e.message().to_string(),
                                    details: bq_api::google::rpc::Status::decode(e.details())
                                        .map(|s| s.details)
                                        .unwrap_or_default(),
                                },
                            )),
                            write_stream: stream.clone(),
                            row_errors,
                            ..Default::default()
                        }
                    }
                };
                if tx.send(Ok(response)).await.is_err() {
                    break;
                }
            }
            operation.finish(code);
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(rx))))
    }
    async fn get_write_stream(
        &self,
        request: Request<api::GetWriteStreamRequest>,
    ) -> Result<api::WriteStream> {
        let storage = self.clone();
        let name = request.into_inner().name;
        let stream = tokio::task::spawn_blocking(move || {
            write::get(&storage.writes, &storage.engine, &name)
        })
        .await
        .map_err(|_| Status::internal("Internal error"))??;
        Ok(Response::new(stream))
    }
    async fn finalize_write_stream(
        &self,
        request: Request<api::FinalizeWriteStreamRequest>,
    ) -> Result<api::FinalizeWriteStreamResponse> {
        Ok(Response::new(write::finalize(
            &self.writes,
            &request.into_inner().name,
        )?))
    }
    async fn batch_commit_write_streams(
        &self,
        request: Request<api::BatchCommitWriteStreamsRequest>,
    ) -> Result<api::BatchCommitWriteStreamsResponse> {
        let req = request.into_inner();
        let storage = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            write::commit(
                &storage.writes,
                &storage.engine,
                &req.parent,
                &req.write_streams,
            )
        })
        .await
        .map_err(|_| Status::internal("Internal error"))??;
        Ok(Response::new(result))
    }
    async fn flush_rows(
        &self,
        request: Request<api::FlushRowsRequest>,
    ) -> Result<api::FlushRowsResponse> {
        let req = request.into_inner();
        let offset = req
            .offset
            .ok_or_else(|| Status::invalid_argument("missing offset"))?;
        let storage = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            write::flush(&storage.writes, &storage.engine, &req.write_stream, offset)
        })
        .await
        .map_err(|_| Status::internal("Internal error"))??;
        Ok(Response::new(result))
    }
}
async fn observe<T>(
    name: &'static str,
    future: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let operation = Operation::new(name);
    let result = future.await;
    operation.finish(result.as_ref().err().map_or(tonic::Code::Ok, Status::code));
    result
}

#[tonic::async_trait]
impl api::big_query_read_server::BigQueryRead for Storage {
    type ReadRowsStream = StreamOf<api::ReadRowsResponse>;
    async fn create_read_session(
        &self,
        request: Request<api::CreateReadSessionRequest>,
    ) -> Result<api::ReadSession> {
        observe(
            "create_read_session",
            Storage::create_read_session(self, request),
        )
        .await
    }
    async fn read_rows(
        &self,
        request: Request<api::ReadRowsRequest>,
    ) -> Result<Self::ReadRowsStream> {
        Storage::read_rows(self, request).await
    }
    async fn split_read_stream(
        &self,
        request: Request<api::SplitReadStreamRequest>,
    ) -> Result<api::SplitReadStreamResponse> {
        observe(
            "split_read_stream",
            Storage::split_read_stream(self, request),
        )
        .await
    }
}

fn convert<A: Message, B: Message + Default>(value: A) -> std::result::Result<B, Status> {
    B::decode(value.encode_to_vec().as_slice())
        .map_err(|_| Status::internal("Invalid Storage protocol message"))
}

#[tonic::async_trait]
impl beta::big_query_read_server::BigQueryRead for Storage {
    type ReadRowsStream = StreamOf<beta::ReadRowsResponse>;
    async fn create_read_session(
        &self,
        request: Request<beta::CreateReadSessionRequest>,
    ) -> Result<beta::ReadSession> {
        let response =
            Storage::create_read_session(self, Request::new(convert(request.into_inner())?))
                .await?;
        Ok(Response::new(convert(response.into_inner())?))
    }
    async fn read_rows(
        &self,
        request: Request<beta::ReadRowsRequest>,
    ) -> Result<Self::ReadRowsStream> {
        let response =
            Storage::read_rows(self, Request::new(convert(request.into_inner())?)).await?;
        Ok(Response::new(Box::pin(response.into_inner().map(|item| {
            item.and_then(|value| {
                use api::read_rows_response::{Rows, Schema};
                Ok(beta::ReadRowsResponse {
                    row_count: value.row_count,
                    stats: value.stats.map(convert).transpose()?,
                    throttle_state: value.throttle_state.map(convert).transpose()?,
                    rows: value.rows.map(|rows| match rows {
                        Rows::AvroRows(v) => {
                            beta::read_rows_response::Rows::AvroRows(beta::AvroRows {
                                serialized_binary_rows: v.serialized_binary_rows,
                            })
                        }
                        Rows::ArrowRecordBatch(v) => {
                            beta::read_rows_response::Rows::ArrowRecordBatch(
                                beta::ArrowRecordBatch {
                                    serialized_record_batch: v.serialized_record_batch,
                                },
                            )
                        }
                    }),
                    schema: value.schema.map(|schema| match schema {
                        Schema::AvroSchema(v) => {
                            beta::read_rows_response::Schema::AvroSchema(beta::AvroSchema {
                                schema: v.schema,
                            })
                        }
                        Schema::ArrowSchema(v) => {
                            beta::read_rows_response::Schema::ArrowSchema(beta::ArrowSchema {
                                serialized_schema: v.serialized_schema,
                            })
                        }
                    }),
                })
            })
        }))))
    }
    async fn split_read_stream(
        &self,
        request: Request<beta::SplitReadStreamRequest>,
    ) -> Result<beta::SplitReadStreamResponse> {
        let response =
            Storage::split_read_stream(self, Request::new(convert(request.into_inner())?)).await?;
        Ok(Response::new(convert(response.into_inner())?))
    }
}

#[tonic::async_trait]
impl api::big_query_write_server::BigQueryWrite for Storage {
    type AppendRowsStream = StreamOf<api::AppendRowsResponse>;
    async fn create_write_stream(
        &self,
        request: Request<api::CreateWriteStreamRequest>,
    ) -> Result<api::WriteStream> {
        observe(
            "create_write_stream",
            Storage::create_write_stream(self, request),
        )
        .await
    }
    async fn append_rows(
        &self,
        request: Request<tonic::Streaming<api::AppendRowsRequest>>,
    ) -> Result<Self::AppendRowsStream> {
        Storage::append_rows(self, request).await
    }
    async fn get_write_stream(
        &self,
        request: Request<api::GetWriteStreamRequest>,
    ) -> Result<api::WriteStream> {
        observe("get_write_stream", Storage::get_write_stream(self, request)).await
    }
    async fn finalize_write_stream(
        &self,
        request: Request<api::FinalizeWriteStreamRequest>,
    ) -> Result<api::FinalizeWriteStreamResponse> {
        observe(
            "finalize_write_stream",
            Storage::finalize_write_stream(self, request),
        )
        .await
    }
    async fn batch_commit_write_streams(
        &self,
        request: Request<api::BatchCommitWriteStreamsRequest>,
    ) -> Result<api::BatchCommitWriteStreamsResponse> {
        observe(
            "batch_commit_write_streams",
            Storage::batch_commit_write_streams(self, request),
        )
        .await
    }
    async fn flush_rows(
        &self,
        request: Request<api::FlushRowsRequest>,
    ) -> Result<api::FlushRowsResponse> {
        observe("flush_rows", Storage::flush_rows(self, request)).await
    }
}

pub async fn serve(
    listener: tokio::net::TcpListener,
    engine: Engine,
    token: Option<Arc<str>>,
) -> std::result::Result<(), tonic::transport::Error> {
    let authorize = move |request: Request<()>| {
        let header = request
            .metadata()
            .get("authorization")
            .and_then(|v| v.to_str().ok());
        if token
            .as_ref()
            .is_some_and(|token| !bq_api::accepts_bearer(token, header))
        {
            Operation::new("authenticate").finish(tonic::Code::Unauthenticated);
            return Err(Status::unauthenticated("Missing or invalid bearer token"));
        }
        Ok(request)
    };
    let service = Storage {
        engine,
        sessions: Default::default(),
        writes: Default::default(),
        next: Default::default(),
        snapshot_slots: Arc::new(tokio::sync::Semaphore::new(2)),
    };
    tonic::transport::Server::builder()
        .add_service(
            api::big_query_read_server::BigQueryReadServer::with_interceptor(
                service.clone(),
                authorize.clone(),
            ),
        )
        .add_service(
            beta::big_query_read_server::BigQueryReadServer::with_interceptor(
                service.clone(),
                authorize.clone(),
            ),
        )
        .add_service(
            api::big_query_write_server::BigQueryWriteServer::with_interceptor(service, authorize),
        )
        .serve_with_incoming(TcpListenerStream::new(listener))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_writer_schemas_and_rows_are_rejected() {
        use api::append_rows_request::{ArrowData, ProtoData};
        assert_eq!(
            descriptor(api::ProtoSchema {
                proto_descriptor: Some(Default::default())
            })
            .unwrap_err()
            .code(),
            tonic::Code::InvalidArgument
        );
        let schema = api::ProtoSchema {
            proto_descriptor: Some(prost_types::DescriptorProto {
                name: Some("Row".into()),
                field: vec![prost_types::FieldDescriptorProto {
                    name: Some("n".into()),
                    number: Some(1),
                    label: Some(1),
                    r#type: Some(3),
                    ..Default::default()
                }],
                ..Default::default()
            }),
        };
        let mut saved = None;
        assert_eq!(
            decode_proto(
                ProtoData {
                    writer_schema: Some(schema),
                    rows: None
                },
                &mut saved,
                &mut Vec::new()
            )
            .unwrap_err()
            .code(),
            tonic::Code::InvalidArgument
        );
        assert_eq!(
            decode_proto(
                ProtoData {
                    writer_schema: None,
                    rows: Some(api::ProtoRows {
                        serialized_rows: vec![vec![0xff]]
                    })
                },
                &mut saved,
                &mut Vec::new()
            )
            .unwrap_err()
            .code(),
            tonic::Code::InvalidArgument
        );
        let mut arrow = None;
        assert_eq!(
            decode_arrow(ArrowData::default(), &mut arrow)
                .unwrap_err()
                .code(),
            tonic::Code::InvalidArgument
        );
        assert_eq!(
            decode_arrow(
                ArrowData {
                    writer_schema: Some(api::ArrowSchema {
                        serialized_schema: vec![1]
                    }),
                    rows: None
                },
                &mut arrow
            )
            .unwrap_err()
            .code(),
            tonic::Code::InvalidArgument
        );
        assert_eq!(
            decode_arrow(
                ArrowData {
                    writer_schema: None,
                    rows: Some(api::ArrowRecordBatch::default())
                },
                &mut arrow
            )
            .unwrap_err()
            .code(),
            tonic::Code::InvalidArgument
        );
    }
    #[tokio::test]
    async fn fallback_stream_reads_offsets_and_reports_errors() {
        use tokio_stream::StreamExt;
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset(
                "p",
                serde_json::json!({"datasetReference":{"datasetId":"d"}}),
            )
            .unwrap();
        engine.create_table("p", "d", serde_json::json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
        engine
            .insert(
                "p",
                "d",
                "t",
                &[serde_json::json!({"n":1}), serde_json::json!({"n":2})],
            )
            .unwrap();
        let storage = Storage {
            engine: engine.clone(),
            sessions: Default::default(),
            writes: Default::default(),
            next: Default::default(),
            snapshot_slots: Arc::new(tokio::sync::Semaphore::new(2)),
        };
        let name = "projects/p/locations/us/sessions/s/streams/0";
        storage.sessions.lock().unwrap().insert(
            name.into(),
            ReadStream {
                project: "p".into(),
                sql: bq_engine::table_sql("p", "d", "t").unwrap(),
                created: Instant::now(),
                avro_schema: None,
                arrow_compression: None,
                picos: false,
                response_compression: false,
                job_schema: None,
                snapshot: None,
                start: 0,
                end: 0,
            },
        );
        let split = storage
            .split_read_stream(Request::new(api::SplitReadStreamRequest {
                name: name.into(),
                fraction: 0.5,
            }))
            .await
            .unwrap()
            .into_inner();
        assert!(split.primary_stream.is_none());
        assert!(split.remainder_stream.is_none());
        for (offset, expected) in [(0, 2), (1, 1), (2, 0)] {
            let mut rows = storage
                .read_rows(Request::new(api::ReadRowsRequest {
                    read_stream: name.into(),
                    offset,
                    ..Default::default()
                }))
                .await
                .unwrap()
                .into_inner();
            let mut count = 0;
            while let Some(row) = rows.next().await {
                count += row.unwrap().row_count;
            }
            assert_eq!(count, expected);
        }
        engine.delete_table("p", "d", "t").unwrap();
        let mut rows = storage
            .read_rows(Request::new(api::ReadRowsRequest {
                read_stream: name.into(),
                ..Default::default()
            }))
            .await
            .unwrap()
            .into_inner();
        assert!(rows.next().await.unwrap().is_err());
    }
}
