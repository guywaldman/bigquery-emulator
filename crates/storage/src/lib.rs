#![allow(clippy::result_large_err)]
mod write;

use arrow_ipc::writer::{DictionaryTracker, IpcDataGenerator, IpcWriteOptions, write_message};
use bq_api::google::cloud::bigquery::storage::v1 as api;
use bq_engine::Engine;
use futures_core::Stream;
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
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::{Request, Response, Status};

type Sessions = Arc<Mutex<HashMap<String, (String, String, Instant, Option<String>)>>>;

#[derive(Clone)]
struct Storage {
    engine: Engine,
    sessions: Sessions,
    writes: write::Writes,
    next: Arc<AtomicU64>,
}
type Result<T> = std::result::Result<Response<T>, Status>;
type StreamOf<T> = Pin<Box<dyn Stream<Item = std::result::Result<T, Status>> + Send>>;
fn status(e: bq_engine::Error) -> Status {
    match e {
        bq_engine::Error::Invalid(s) => Status::invalid_argument(s),
        bq_engine::Error::NotFound(s) => Status::not_found(s),
        bq_engine::Error::Conflict(s) => Status::already_exists(s),
        bq_engine::Error::Internal(s) => Status::internal(s),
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
fn ipc_schema(batch: &arrow_array::RecordBatch) -> std::result::Result<Vec<u8>, Status> {
    let options = IpcWriteOptions::default();
    let generator = IpcDataGenerator::default();
    let mut tracker = DictionaryTracker::new(false);
    let mut bytes = Vec::new();
    write_message(
        &mut bytes,
        generator.schema_to_bytes_with_dictionary_tracker(&batch.schema(), &mut tracker, &options),
        &options,
    )
    .map_err(|e| Status::internal(e.to_string()))?;
    Ok(bytes)
}
fn ipc_batch(batch: &arrow_array::RecordBatch) -> std::result::Result<Vec<u8>, Status> {
    let options = IpcWriteOptions::default();
    let generator = IpcDataGenerator::default();
    let mut tracker = DictionaryTracker::new(false);
    let mut bytes = Vec::new();
    let (dicts, encoded) = generator
        .encode(batch, &mut tracker, &options, &mut Default::default())
        .map_err(|e| Status::internal(e.to_string()))?;
    if !dicts.is_empty() {
        return Err(Status::unimplemented("dictionary encoded Arrow columns"));
    }
    write_message(&mut bytes, encoded, &options).map_err(|e| Status::internal(e.to_string()))?;
    Ok(bytes)
}
#[tonic::async_trait]
impl api::big_query_read_server::BigQueryRead for Storage {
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
        let mut sql = bq_engine::table_sql(p, d, t).map_err(status)?;
        if let Some(o) = &session.read_options {
            if o.sample_percentage.is_some()
                || o.response_compression_codec.unwrap_or_default() != 0
                || o.output_format_serialization_options.is_some()
            {
                return Err(Status::unimplemented("read options"));
            }
            if !o.selected_fields.is_empty() {
                let engine = self.engine.clone();
                let (project, dataset, table_name) = (p.to_owned(), d.to_owned(), t.to_owned());
                let resource = tokio::task::spawn_blocking(move || {
                    engine
                        .get_table(&project, &dataset, &table_name)
                        .map_err(status)
                })
                .await
                .map_err(|e| Status::internal(e.to_string()))??;
                let fields = resource["schema"]["fields"]
                    .as_array()
                    .ok_or_else(|| Status::internal("missing table schema"))?;
                let selected: Vec<_> = fields
                    .iter()
                    .filter_map(|f| f["name"].as_str())
                    .filter(|name| o.selected_fields.iter().any(|s| s == name))
                    .collect();
                if selected.len() != o.selected_fields.len() {
                    return Err(Status::invalid_argument("invalid selected fields"));
                }
                let columns = selected
                    .iter()
                    .map(|s| format!("\"{}\"", s.replace('"', "\"\"")))
                    .collect::<Vec<_>>()
                    .join(", ");
                sql = sql.replacen("SELECT *", &format!("SELECT {columns}"), 1);
            }
            if !o.row_restriction.is_empty() {
                if o.row_restriction.contains(';') {
                    return Err(Status::invalid_argument("invalid row restriction"));
                }
                sql.push_str(" WHERE ");
                sql.push_str(&o.row_restriction);
            }
        }
        let engine = self.engine.clone();
        let project = p.to_owned();
        let query = format!("SELECT * FROM ({sql}) AS read_session LIMIT 0");
        let (schema, avro_schema) = tokio::task::spawn_blocking(move || {
            let mut schema = None;
            #[allow(unused_mut)]
            let mut avro_schema = None;
            engine
                .stream(&project, &query, &serde_json::json!({}), |batch| {
                    if schema.is_none() {
                        #[cfg(feature = "avro")]
                        if avro_format {
                            avro_schema = Some(
                                serde_json::to_string(&bq_export::avro::schema(&batch.schema())?)
                                    .map_err(|e| bq_engine::Error::Internal(e.to_string()))?,
                            );
                        }
                        schema = Some(
                            ipc_schema(&batch)
                                .map_err(|e| bq_engine::Error::Internal(e.to_string()))?,
                        );
                    }
                    Ok(())
                })
                .map_err(status)?;
            Ok::<_, Status>((schema, avro_schema))
        })
        .await
        .map_err(|e| Status::internal(e.to_string()))??;
        let stream = format!(
            "{}/locations/us/sessions/{}/streams/0",
            req.parent,
            self.next.fetch_add(1, Ordering::Relaxed)
        );
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| Status::internal("session lock"))?;
        sessions.retain(|_, v| v.2.elapsed() < Duration::from_secs(21600));
        if sessions.len() >= 10000 {
            return Err(Status::resource_exhausted("too many sessions"));
        }
        sessions.insert(
            stream.clone(),
            (p.to_owned(), sql, Instant::now(), avro_schema.clone()),
        );
        session.name = stream.rsplit_once("/streams/").unwrap().0.to_owned();
        session.streams = vec![api::ReadStream { name: stream }];
        session.schema = Some(if let Some(schema) = avro_schema {
            api::read_session::Schema::AvroSchema(api::AvroSchema { schema })
        } else {
            api::read_session::Schema::ArrowSchema(api::ArrowSchema {
                serialized_schema: schema.unwrap_or_default(),
            })
        });
        Ok(Response::new(session))
    }
    type ReadRowsStream = StreamOf<api::ReadRowsResponse>;
    async fn read_rows(
        &self,
        request: Request<api::ReadRowsRequest>,
    ) -> Result<Self::ReadRowsStream> {
        let req = request.into_inner();
        if req.offset < 0 {
            return Err(Status::invalid_argument("negative offset"));
        }
        let (project, sql, created, avro_schema) = self
            .sessions
            .lock()
            .map_err(|_| Status::internal("session lock"))?
            .get(&req.read_stream)
            .cloned()
            .ok_or_else(|| Status::not_found("stream not found"))?;
        if created.elapsed() >= Duration::from_secs(21600) {
            return Err(Status::not_found("stream expired"));
        }
        let engine = self.engine.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        tokio::task::spawn_blocking(move || {
            let mut skip = req.offset as usize;
            let result = engine.stream(&project, &sql, &serde_json::json!({}), |batch| {
                let n = skip.min(batch.num_rows());
                skip -= n;
                let batch = batch.slice(n, batch.num_rows() - n);
                if batch.num_rows() == 0 {
                    return Ok(());
                }
                let rows = if let Some(ref schema) = avro_schema {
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
                    let bytes =
                        ipc_batch(&batch).map_err(|e| bq_engine::Error::Internal(e.to_string()))?;
                    #[allow(deprecated)]
                    api::read_rows_response::Rows::ArrowRecordBatch(api::ArrowRecordBatch {
                        serialized_record_batch: bytes,
                        row_count: batch.num_rows() as i64,
                    })
                };
                let response = api::ReadRowsResponse {
                    rows: Some(rows),
                    row_count: batch.num_rows() as i64,
                    ..Default::default()
                };
                tx.blocking_send(Ok(response))
                    .map_err(|_| bq_engine::Error::Internal("reader disconnected".into()))?;
                Ok(())
            });
            if let Err(e) = result {
                let _ = tx.blocking_send(Err(status(e)));
            }
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(rx))))
    }
    async fn split_read_stream(
        &self,
        _: Request<api::SplitReadStreamRequest>,
    ) -> Result<api::SplitReadStreamResponse> {
        Err(Status::unimplemented("split read stream"))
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
    .map_err(|e| Status::invalid_argument(e.to_string()))?;
    pool.get_message_by_name(&name)
        .ok_or_else(|| Status::invalid_argument("message descriptor not found"))
}
fn decode_proto(
    data: api::append_rows_request::ProtoData,
    schema: &mut Option<MessageDescriptor>,
) -> std::result::Result<Vec<serde_json::Value>, Status> {
    if let Some(writer) = data.writer_schema {
        *schema = Some(descriptor(writer)?);
    }
    let schema = schema
        .as_ref()
        .ok_or_else(|| Status::invalid_argument("missing writer schema"))?;
    data.rows
        .ok_or_else(|| Status::invalid_argument("missing rows"))?
        .serialized_rows
        .into_iter()
        .map(|row| {
            let message = DynamicMessage::decode(schema.clone(), row.as_slice())
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
            message
                .serialize_with_options(
                    serde_json::value::Serializer,
                    &prost_reflect::SerializeOptions::new().use_proto_field_name(true),
                )
                .map_err(|e| Status::invalid_argument(e.to_string()))
        })
        .collect()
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
        .map_err(|e| Status::invalid_argument(e.to_string()))?;
    reader
        .map(|batch| batch.map_err(|e| Status::invalid_argument(e.to_string())))
        .collect()
}
fn append(
    storage: &Storage,
    stream: &str,
    request: api::AppendRowsRequest,
    schema: &mut Option<MessageDescriptor>,
    arrow_schema: &mut Option<Vec<u8>>,
) -> std::result::Result<Option<i64>, Status> {
    let offset = request.offset;
    let rows = match request.rows {
        Some(api::append_rows_request::Rows::ProtoRows(data)) => decode_proto(data, schema)?,
        Some(api::append_rows_request::Rows::ArrowRows(data)) => {
            let batches = decode_arrow(data, arrow_schema)?;
            let mut writer = arrow_json::ArrayWriter::new(Vec::new());
            for batch in batches {
                writer
                    .write(&batch)
                    .map_err(|e| Status::invalid_argument(e.to_string()))?;
            }
            writer
                .finish()
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
            serde_json::from_slice(&writer.into_inner())
                .map_err(|e| Status::invalid_argument(e.to_string()))?
        }
        None => return Err(Status::invalid_argument("missing rows")),
    };
    write::append(&storage.writes, &storage.engine, stream, offset, rows)
}
#[tonic::async_trait]
impl api::big_query_write_server::BigQueryWrite for Storage {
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
        .map_err(|e| Status::internal(e.to_string()))??;
        Ok(Response::new(result))
    }
    type AppendRowsStream = StreamOf<api::AppendRowsResponse>;
    async fn append_rows(
        &self,
        request: Request<tonic::Streaming<api::AppendRowsRequest>>,
    ) -> Result<Self::AppendRowsStream> {
        let mut input = request.into_inner();
        let storage = self.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        tokio::spawn(async move {
            let mut stream = String::new();
            let mut schema: Option<MessageDescriptor> = None;
            let mut arrow_schema: Option<Vec<u8>> = None;
            loop {
                let request = match input.message().await {
                    Ok(Some(r)) => r,
                    Ok(None) => break,
                    Err(e) => {
                        let _ = tx.send(Err(e)).await;
                        break;
                    }
                };
                if !request.write_stream.is_empty() {
                    stream = request.write_stream.clone();
                }
                let target_stream = stream.clone();
                let storage = storage.clone();
                let worker = tokio::task::spawn_blocking(move || {
                    let result = append(
                        &storage,
                        &target_stream,
                        request,
                        &mut schema,
                        &mut arrow_schema,
                    );
                    (result, schema, arrow_schema)
                })
                .await;
                let result = match worker {
                    Ok((result, updated_schema, updated_arrow_schema)) => {
                        schema = updated_schema;
                        arrow_schema = updated_arrow_schema;
                        result
                    }
                    Err(e) => {
                        let _ = tx.send(Err(Status::internal(e.to_string()))).await;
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
                    Err(e) => api::AppendRowsResponse {
                        response: Some(api::append_rows_response::Response::Error(
                            bq_api::google::rpc::Status {
                                code: e.code() as i32,
                                message: e.message().to_string(),
                                details: vec![],
                            },
                        )),
                        write_stream: stream.clone(),
                        ..Default::default()
                    },
                };
                if tx.send(Ok(response)).await.is_err() {
                    break;
                }
            }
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
        .map_err(|e| Status::internal(e.to_string()))??;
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
        .map_err(|e| Status::internal(e.to_string()))??;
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
        .map_err(|e| Status::internal(e.to_string()))??;
        Ok(Response::new(result))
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
            return Err(Status::unauthenticated("Missing or invalid bearer token"));
        }
        Ok(request)
    };
    let service = Storage {
        engine,
        sessions: Default::default(),
        writes: Default::default(),
        next: Default::default(),
    };
    tonic::transport::Server::builder()
        .add_service(
            api::big_query_read_server::BigQueryReadServer::with_interceptor(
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
