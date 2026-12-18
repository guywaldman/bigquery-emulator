use bq_api::google::cloud::bigquery::storage::v1 as api;
use prost::Message;
use serde_json::json;

#[derive(Clone, PartialEq, Message)]
struct Row {
    #[prost(string, optional, tag = "1")]
    name: Option<String>,
    #[prost(int64, optional, tag = "2")]
    count: Option<i64>,
}

#[tokio::test]
async fn write_and_read_over_grpc() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"name","type":"STRING"},{"name":"count","type":"INTEGER"}]}})).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(bq_storage::serve(listener, engine, None));
    let mut write = api::big_query_write_client::BigQueryWriteClient::connect(endpoint.clone())
        .await
        .unwrap();
    let field = |name: &str, number: i32, typ: i32| prost_types::FieldDescriptorProto {
        name: Some(name.into()),
        number: Some(number),
        label: Some(1),
        r#type: Some(typ),
        ..Default::default()
    };
    let schema = api::ProtoSchema {
        proto_descriptor: Some(prost_types::DescriptorProto {
            name: Some("Row".into()),
            field: vec![field("name", 1, 9), field("count", 2, 3)],
            ..Default::default()
        }),
    };
    let rows = api::ProtoRows {
        serialized_rows: vec![
            Row {
                name: Some("Ada".into()),
                count: Some(7),
            }
            .encode_to_vec(),
        ],
    };
    let req = api::AppendRowsRequest {
        write_stream: "projects/p/datasets/d/tables/t/_default".into(),
        rows: Some(api::append_rows_request::Rows::ProtoRows(
            api::append_rows_request::ProtoData {
                writer_schema: Some(schema),
                rows: Some(rows),
            },
        )),
        ..Default::default()
    };
    let mut responses = write
        .append_rows(tokio_stream::iter(vec![req]))
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        responses.message().await.unwrap().unwrap().response,
        Some(api::append_rows_response::Response::AppendResult(_))
    ));
    let batch = arrow_array::RecordBatch::try_from_iter(vec![
        (
            "name",
            std::sync::Arc::new(arrow_array::StringArray::from(vec!["Lin"]))
                as std::sync::Arc<dyn arrow_array::Array>,
        ),
        (
            "count",
            std::sync::Arc::new(arrow_array::Int64Array::from(vec![3]))
                as std::sync::Arc<dyn arrow_array::Array>,
        ),
    ])
    .unwrap();
    let schema = {
        let mut buffer = Vec::new();
        let options = arrow_ipc::writer::IpcWriteOptions::default();
        let generator = arrow_ipc::writer::IpcDataGenerator::default();
        let mut tracker = arrow_ipc::writer::DictionaryTracker::new(false);
        arrow_ipc::writer::write_message(
            &mut buffer,
            generator.schema_to_bytes_with_dictionary_tracker(
                &batch.schema(),
                &mut tracker,
                &options,
            ),
            &options,
        )
        .unwrap();
        buffer
    };
    let data = {
        let mut buffer = Vec::new();
        let options = arrow_ipc::writer::IpcWriteOptions::default();
        let generator = arrow_ipc::writer::IpcDataGenerator::default();
        let mut tracker = arrow_ipc::writer::DictionaryTracker::new(false);
        let (_, encoded) = generator
            .encode(&batch, &mut tracker, &options, &mut Default::default())
            .unwrap();
        arrow_ipc::writer::write_message(&mut buffer, encoded, &options).unwrap();
        buffer
    };
    #[allow(deprecated)]
    let req = api::AppendRowsRequest {
        write_stream: "projects/p/datasets/d/tables/t/streams/_default".into(),
        rows: Some(api::append_rows_request::Rows::ArrowRows(
            api::append_rows_request::ArrowData {
                writer_schema: Some(api::ArrowSchema {
                    serialized_schema: schema,
                }),
                rows: Some(api::ArrowRecordBatch {
                    serialized_record_batch: data,
                    row_count: 1,
                }),
            },
        )),
        ..Default::default()
    };
    let mut responses = write
        .append_rows(tokio_stream::iter(vec![req]))
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        responses.message().await.unwrap().unwrap().response,
        Some(api::append_rows_response::Response::AppendResult(_))
    ));
    let mut read = api::big_query_read_client::BigQueryReadClient::connect(endpoint.clone())
        .await
        .unwrap();
    let session = read
        .create_read_session(api::CreateReadSessionRequest {
            parent: "projects/p".into(),
            read_session: Some(api::ReadSession {
                table: "projects/p/datasets/d/tables/t".into(),
                data_format: api::DataFormat::Arrow as i32,
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    let mut beta = bq_api::google::cloud::bigquery::storage::v1beta2::big_query_read_client::BigQueryReadClient::connect(endpoint.clone()).await.unwrap();
    let beta_session = beta
        .create_read_session(
            bq_api::google::cloud::bigquery::storage::v1beta2::CreateReadSessionRequest {
                parent: "projects/p".into(),
                read_session: Some(
                    bq_api::google::cloud::bigquery::storage::v1beta2::ReadSession {
                        table: "projects/p/datasets/d/tables/t".into(),
                        data_format: 2,
                        ..Default::default()
                    },
                ),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .into_inner();
    let mut beta_rows = beta
        .read_rows(
            bq_api::google::cloud::bigquery::storage::v1beta2::ReadRowsRequest {
                read_stream: beta_session.streams[0].name.clone(),
                offset: 0,
            },
        )
        .await
        .unwrap()
        .into_inner();
    let beta_response = beta_rows.message().await.unwrap().unwrap();
    assert_eq!(beta_response.row_count, 2);
    assert!(beta_response.schema.is_some());
    let mut empty = read
        .read_rows(api::ReadRowsRequest {
            read_stream: session.streams[0].name.clone(),
            offset: 2,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    let empty_response = empty.message().await.unwrap().unwrap();
    assert_eq!(empty_response.row_count, 0);
    assert!(empty_response.schema.is_some());
    assert!(
        matches!(empty_response.rows, Some(api::read_rows_response::Rows::ArrowRecordBatch(ref batch)) if !batch.serialized_record_batch.is_empty())
    );
    let schema = match session.schema.unwrap() {
        api::read_session::Schema::ArrowSchema(s) => s.serialized_schema,
        _ => panic!(),
    };
    let split = read
        .split_read_stream(api::SplitReadStreamRequest {
            name: session.streams[0].name.clone(),
            fraction: 0.5,
        })
        .await
        .unwrap()
        .into_inner();
    for split_stream in [
        split.primary_stream.unwrap(),
        split.remainder_stream.unwrap(),
    ] {
        let mut rows = read
            .read_rows(api::ReadRowsRequest {
                read_stream: split_stream.name,
                ..Default::default()
            })
            .await
            .unwrap()
            .into_inner();
        assert_eq!(rows.message().await.unwrap().unwrap().row_count, 1);
        assert!(rows.message().await.unwrap().is_none());
    }
    let mut resumed = read
        .read_rows(api::ReadRowsRequest {
            read_stream: session.streams[0].name.clone(),
            offset: 1,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resumed.message().await.unwrap().unwrap().row_count, 1);
    assert!(resumed.message().await.unwrap().is_none());
    let mut stream = read
        .read_rows(api::ReadRowsRequest {
            read_stream: session.streams[0].name.clone(),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    let response = stream.message().await.unwrap().unwrap();
    assert!(matches!(
        response.schema,
        Some(api::read_rows_response::Schema::ArrowSchema(_))
    ));
    assert_eq!(response.row_count, 2);
    let batch = match response.rows.unwrap() {
        api::read_rows_response::Rows::ArrowRecordBatch(b) => b.serialized_record_batch,
        _ => panic!(),
    };
    let mut bytes = schema;
    bytes.extend(batch);
    bytes.extend([255, 255, 255, 255, 0, 0, 0, 0]);
    let mut reader =
        arrow_ipc::reader::StreamReader::try_new(std::io::Cursor::new(bytes), None).unwrap();
    let batch = reader.next().unwrap().unwrap();
    assert_eq!(batch.num_rows(), 2);
    assert_eq!(
        batch
            .column(0)
            .as_any()
            .downcast_ref::<arrow_array::StringArray>()
            .unwrap()
            .value(0),
        "Ada"
    );
    assert_eq!(
        batch
            .column(1)
            .as_any()
            .downcast_ref::<arrow_array::Int64Array>()
            .unwrap()
            .value(0),
        7
    );
    task.abort();
}

#[tokio::test]
async fn explicit_stream_visibility_and_offsets() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"name","type":"STRING"},{"name":"count","type":"INTEGER"}]}})).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(bq_storage::serve(listener, engine.clone(), None));
    let mut client = api::big_query_write_client::BigQueryWriteClient::connect(endpoint)
        .await
        .unwrap();
    let parent = "projects/p/datasets/d/tables/t";
    let mut streams = Vec::new();
    for kind in [
        api::write_stream::Type::Committed,
        api::write_stream::Type::Pending,
        api::write_stream::Type::Buffered,
    ] {
        let stream = client
            .create_write_stream(api::CreateWriteStreamRequest {
                parent: parent.into(),
                write_stream: Some(api::WriteStream {
                    r#type: kind as i32,
                    ..Default::default()
                }),
            })
            .await
            .unwrap()
            .into_inner();
        assert_eq!(stream.table_schema.unwrap().fields.len(), 2);
        streams.push(stream.name);
    }
    let field = |name: &str, number: i32, typ: i32| prost_types::FieldDescriptorProto {
        name: Some(name.into()),
        number: Some(number),
        label: Some(1),
        r#type: Some(typ),
        ..Default::default()
    };
    let schema = api::ProtoSchema {
        proto_descriptor: Some(prost_types::DescriptorProto {
            name: Some("Row".into()),
            field: vec![field("name", 1, 9), field("count", 2, 3)],
            ..Default::default()
        }),
    };
    for (i, stream) in streams.iter().enumerate() {
        let req = api::AppendRowsRequest {
            write_stream: stream.clone(),
            offset: Some(0),
            rows: Some(api::append_rows_request::Rows::ProtoRows(
                api::append_rows_request::ProtoData {
                    writer_schema: Some(schema.clone()),
                    rows: Some(api::ProtoRows {
                        serialized_rows: vec![
                            Row {
                                name: Some(format!("row{i}")),
                                count: Some(i as i64),
                            }
                            .encode_to_vec(),
                        ],
                    }),
                },
            )),
            ..Default::default()
        };
        let mut response = client
            .append_rows(tokio_stream::iter(vec![req.clone(), req]))
            .await
            .unwrap()
            .into_inner();
        let first = response.message().await.unwrap().unwrap();
        assert!(matches!(
            first.response,
            Some(api::append_rows_response::Response::AppendResult(
                api::append_rows_response::AppendResult { offset: Some(0) }
            ))
        ));
        let api::append_rows_response::Response::Error(error) =
            response.message().await.unwrap().unwrap().response.unwrap()
        else {
            panic!("expected error")
        };
        assert_eq!(error.code, 6);
        assert_eq!(error.details.len(), 1);
        assert_eq!(
            error.details[0].type_url,
            "type.googleapis.com/google.cloud.bigquery.storage.v1.StorageError"
        );
        let detail = api::StorageError::decode(error.details[0].value.as_slice()).unwrap();
        assert_eq!(detail.code, 8);
        assert_eq!(detail.entity, streams[i]);
    }
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
        1
    );
    client
        .flush_rows(api::FlushRowsRequest {
            write_stream: streams[2].clone(),
            offset: Some(0),
        })
        .await
        .unwrap();
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
        2
    );
    assert_eq!(
        client
            .finalize_write_stream(api::FinalizeWriteStreamRequest {
                name: streams[1].clone()
            })
            .await
            .unwrap()
            .into_inner()
            .row_count,
        1
    );
    let commit = client
        .batch_commit_write_streams(api::BatchCommitWriteStreamsRequest {
            parent: parent.into(),
            write_streams: vec![streams[1].clone()],
        })
        .await
        .unwrap()
        .into_inner();
    assert!(commit.commit_time.is_some());
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
        3
    );
    let retry = client
        .batch_commit_write_streams(api::BatchCommitWriteStreamsRequest {
            parent: parent.into(),
            write_streams: vec![streams[1].clone()],
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(retry.commit_time, commit.commit_time);
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
        3
    );
    task.abort();
}

#[tokio::test]
async fn read_and_write_validation() {
    use tonic::Code;
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"name","type":"STRING"}]}})).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(bq_storage::serve(listener, engine, None));
    let mut read = api::big_query_read_client::BigQueryReadClient::connect(endpoint.clone())
        .await
        .unwrap();
    let mut write = api::big_query_write_client::BigQueryWriteClient::connect(endpoint)
        .await
        .unwrap();
    assert_eq!(
        read.create_read_session(api::CreateReadSessionRequest::default())
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    for (table, format, max) in [
        ("bad", api::DataFormat::Arrow as i32, 0),
        ("projects/p/datasets/d/tables/t", 0, 0),
        (
            "projects/p/datasets/d/tables/t",
            api::DataFormat::Arrow as i32,
            -1,
        ),
    ] {
        let err = read
            .create_read_session(api::CreateReadSessionRequest {
                read_session: Some(api::ReadSession {
                    table: table.into(),
                    data_format: format,
                    ..Default::default()
                }),
                max_stream_count: max,
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(err.code(), Code::InvalidArgument);
    }
    for options in [
        api::read_session::TableReadOptions {
            selected_fields: vec!["missing".into()],
            ..Default::default()
        },
        api::read_session::TableReadOptions {
            selected_fields: vec!["name".into(), "name".into()],
            ..Default::default()
        },
        api::read_session::TableReadOptions {
            row_restriction: "TRUE; SELECT 1".into(),
            ..Default::default()
        },
        api::read_session::TableReadOptions {
            sample_percentage: Some(101.0),
            ..Default::default()
        },
    ] {
        let error = read
            .create_read_session(api::CreateReadSessionRequest {
                read_session: Some(api::ReadSession {
                    table: "projects/p/datasets/d/tables/t".into(),
                    data_format: api::DataFormat::Arrow as i32,
                    read_options: Some(options),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
    }
    read.create_read_session(api::CreateReadSessionRequest {
        read_session: Some(api::ReadSession {
            table: "projects/p/datasets/d/tables/t".into(),
            data_format: api::DataFormat::Arrow as i32,
            read_options: Some(api::read_session::TableReadOptions {
                selected_fields: vec!["NAME".into()],
                sample_percentage: Some(10.0),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    })
    .await
    .unwrap();
    let error = read
        .create_read_session(api::CreateReadSessionRequest {
            read_session: Some(api::ReadSession {
                table: "projects/p/datasets/d/tables/t".into(),
                data_format: api::DataFormat::Arrow as i32,
                table_modifiers: Some(api::read_session::TableModifiers {
                    snapshot_time: Some(prost_types::Timestamp {
                        seconds: 1,
                        nanos: 0,
                    }),
                }),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::Unimplemented);
    for offset in [-1, 0] {
        let err = read
            .read_rows(api::ReadRowsRequest {
                read_stream: "missing".into(),
                offset,
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(
            err.code(),
            if offset < 0 {
                Code::InvalidArgument
            } else {
                Code::NotFound
            }
        );
    }
    for fraction in [0.0, 1.0, -0.1, f64::NAN] {
        assert_eq!(
            read.split_read_stream(api::SplitReadStreamRequest {
                name: "missing".into(),
                fraction
            })
            .await
            .unwrap_err()
            .code(),
            Code::InvalidArgument
        );
    }
    assert_eq!(
        write
            .create_write_stream(api::CreateWriteStreamRequest::default())
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    assert_eq!(
        write
            .get_write_stream(api::GetWriteStreamRequest {
                name: "missing".into(),
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    assert_eq!(
        write
            .finalize_write_stream(api::FinalizeWriteStreamRequest {
                name: "missing".into()
            })
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    assert_eq!(
        write
            .flush_rows(api::FlushRowsRequest {
                write_stream: "missing".into(),
                offset: None
            })
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    assert_eq!(
        write
            .batch_commit_write_streams(api::BatchCommitWriteStreamsRequest {
                parent: "projects/p/datasets/d/tables/t".into(),
                write_streams: vec![]
            })
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    let requests = vec![
        api::AppendRowsRequest::default(),
        api::AppendRowsRequest {
            write_stream: "projects/p/datasets/d/tables/t/streams/_default".into(),
            ..Default::default()
        },
        api::AppendRowsRequest {
            rows: Some(api::append_rows_request::Rows::ProtoRows(
                api::append_rows_request::ProtoData::default(),
            )),
            ..Default::default()
        },
        api::AppendRowsRequest {
            rows: Some(api::append_rows_request::Rows::ProtoRows(
                api::append_rows_request::ProtoData {
                    writer_schema: Some(api::ProtoSchema::default()),
                    ..Default::default()
                },
            )),
            ..Default::default()
        },
    ];
    let mut responses = write
        .append_rows(tokio_stream::iter(requests))
        .await
        .unwrap()
        .into_inner();
    for message in [
        "write_stream required",
        "missing rows",
        "missing writer schema",
        "missing proto descriptor",
    ] {
        match responses
            .message()
            .await
            .unwrap()
            .unwrap()
            .response
            .unwrap()
        {
            api::append_rows_response::Response::Error(error) => {
                assert_eq!(error.code, Code::InvalidArgument as i32);
                assert_eq!(error.message, message);
            }
            other => panic!("unexpected response: {other:?}"),
        }
    }
    task.abort();
}
