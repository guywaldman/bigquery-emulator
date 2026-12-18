# /// script
# dependencies = ["google-cloud-bigquery", "google-cloud-bigquery-storage", "google-auth", "protobuf", "grpcio", "pyarrow", "fastavro"]
# ///
import os
from decimal import Decimal

import pyarrow as pa
import uuid

import grpc
from google.api_core.client_options import ClientOptions
from google.api_core.exceptions import NotFound
from google.auth.credentials import AnonymousCredentials
from google.cloud import bigquery, bigquery_storage_v1
from google.cloud.bigquery_storage_v1.types import protobuf, storage, stream
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory

project = "e2e"
dataset_id = "storage_" + uuid.uuid4().hex
credentials = AnonymousCredentials()
bq = bigquery.Client(project=project, credentials=credentials, client_options=ClientOptions(api_endpoint=os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")))
channel = grpc.insecure_channel(os.environ.get("BIGQUERY_STORAGE_ENDPOINT", "127.0.0.1:9060"))
write = bigquery_storage_v1.BigQueryWriteClient(transport=bigquery_storage_v1.services.big_query_write.transports.BigQueryWriteGrpcTransport(channel=channel))
read = bigquery_storage_v1.BigQueryReadClient(transport=bigquery_storage_v1.services.big_query_read.transports.BigQueryReadGrpcTransport(channel=channel))
dataset = bq.create_dataset(bigquery.Dataset(f"{project}.{dataset_id}"))
table_id = f"{project}.{dataset_id}.items"
try:
    bq.create_table(bigquery.Table(table_id, schema=[bigquery.SchemaField("name", "STRING"), bigquery.SchemaField("count", "INTEGER")]))
    parent = f"projects/{project}/datasets/{dataset_id}/tables/items"
    default = write.get_write_stream(name=parent + "/streams/_default")
    assert default.name == parent + "/streams/_default"
    assert default.type_ == stream.WriteStream.Type.COMMITTED
    assert [f.name for f in default.table_schema.fields] == ["name", "count"]
    try:
        write.get_write_stream(name=parent + "_missing/streams/_default")
        raise AssertionError("missing table unexpectedly resolved")
    except NotFound:
        pass
    desc = descriptor_pb2.DescriptorProto(name="Row")
    desc.field.add(name="name", number=1, label=1, type=9)
    desc.field.add(name="count", number=2, label=1, type=3)
    pool = descriptor_pool.DescriptorPool()
    pool.Add(descriptor_pb2.FileDescriptorProto(name="row.proto", syntax="proto2", message_type=[desc]))
    row = message_factory.GetMessageClass(pool.FindMessageTypeByName("Row"))
    malformed = storage.AppendRowsRequest(
        write_stream=default.name,
        proto_rows=storage.AppendRowsRequest.ProtoData(
            writer_schema=protobuf.ProtoSchema(proto_descriptor=desc),
            rows=protobuf.ProtoRows(serialized_rows=[row(name="valid").SerializeToString(), b"\xff"]),
        ),
    )
    failure = next(iter(write.append_rows(iter([malformed]))))
    assert failure.error.code == 3
    assert [(error.index, error.code) for error in failure.row_errors] == [(1, 1)]
    validation_table = f"{project}.{dataset_id}.validation"
    bq.create_table(bigquery.Table(validation_table, schema=[
        bigquery.SchemaField("name", "STRING", mode="REQUIRED"),
        bigquery.SchemaField("nested", "RECORD", fields=[bigquery.SchemaField("count", "INTEGER", mode="REQUIRED")]),
    ]))
    validation_parent = f"projects/{project}/datasets/{dataset_id}/tables/validation"
    validation_desc = descriptor_pb2.DescriptorProto(name="Validation")
    validation_desc.field.add(name="name", number=1, label=1, type=9)
    nested = validation_desc.nested_type.add(name="Nested")
    nested.field.add(name="count", number=1, label=1, type=3)
    validation_desc.field.add(name="nested", number=2, label=1, type=11, type_name="Nested")
    validation_pool = descriptor_pool.DescriptorPool()
    validation_pool.Add(descriptor_pb2.FileDescriptorProto(name="validation.proto", syntax="proto2", message_type=[validation_desc]))
    validation_row = message_factory.GetMessageClass(validation_pool.FindMessageTypeByName("Validation"))
    for kind in (stream.WriteStream.Type.PENDING, stream.WriteStream.Type.COMMITTED, stream.WriteStream.Type.BUFFERED):
        pending = write.create_write_stream(parent=validation_parent, write_stream=stream.WriteStream(type_=kind))
        bad = storage.AppendRowsRequest(write_stream=pending.name, offset=0, proto_rows={
            "writer_schema": {"proto_descriptor": validation_desc},
            "rows": {"serialized_rows": [validation_row(name="ok").SerializeToString(), validation_row(nested={}).SerializeToString(), validation_row(name="bad", nested={}).SerializeToString()]},
        })
        result = next(iter(write.append_rows(iter([bad]))))
        assert result.error.code == 3 and [e.index for e in result.row_errors] == [1, 2]
        arrow = pa.record_batch([pa.array([123])], names=["name"])
        bad_arrow = storage.AppendRowsRequest(write_stream=pending.name, offset=0, arrow_rows={
            "writer_schema": {"serialized_schema": arrow.schema.serialize().to_pybytes()},
            "rows": {"serialized_record_batch": arrow.serialize().to_pybytes()},
        })
        result = next(iter(write.append_rows(iter([bad_arrow]))))
        assert result.error.code == 3 and [e.index for e in result.row_errors] == [0]
        good = storage.AppendRowsRequest(write_stream=pending.name, offset=0, proto_rows={
            "writer_schema": {"proto_descriptor": validation_desc},
            "rows": {"serialized_rows": [validation_row(name="ok").SerializeToString()]},
        })
        assert next(iter(write.append_rows(iter([good])))).append_result.offset == 0
        assert write.finalize_write_stream(name=pending.name).row_count == 1
    streams = [write.create_write_stream(parent=parent, write_stream=stream.WriteStream(type=kind)) for kind in (stream.WriteStream.Type.COMMITTED, stream.WriteStream.Type.PENDING, stream.WriteStream.Type.BUFFERED, stream.WriteStream.Type.PENDING)]
    for i, target in enumerate(streams):
        assert len(target.table_schema.fields) == 2
        data = storage.AppendRowsRequest.ProtoData(writer_schema=protobuf.ProtoSchema(proto_descriptor=desc), rows=protobuf.ProtoRows(serialized_rows=[row(name=f"row{i}", count=i).SerializeToString()]))
        request = storage.AppendRowsRequest(write_stream=target.name, offset=0, proto_rows=data)
        responses = iter(write.append_rows(iter([request, request])))
        assert responses.__next__().append_result.offset == 0
        failure = responses.__next__()
        assert failure.error.code == 6
        assert len(failure.error.details) == 1
        detail = storage.StorageError()
        assert failure.error.details[0].Unpack(detail._pb)
        assert detail.code == 8 and detail.entity == target.name
        assert write.get_write_stream(name=target.name).name == target.name
    def visible():
        return sorted(r.name for r in bq.query(f"SELECT name FROM `{table_id}`").result())
    assert visible() == ["row0"]
    write.flush_rows(request=storage.FlushRowsRequest(write_stream=streams[2].name, offset=0))
    assert visible() == ["row0", "row2"]
    assert write.finalize_write_stream(name=streams[1].name).row_count == 1
    commit_request = storage.BatchCommitWriteStreamsRequest(parent=parent, write_streams=[streams[1].name, streams[3].name])
    failed_commit = write.batch_commit_write_streams(request=commit_request)
    assert not failed_commit.commit_time
    assert len(failed_commit.stream_errors) == 1
    assert failed_commit.stream_errors[0].code == 5
    assert failed_commit.stream_errors[0].entity == streams[3].name
    assert visible() == ["row0", "row2"]
    assert write.finalize_write_stream(name=streams[3].name).row_count == 1
    committed = write.batch_commit_write_streams(request=commit_request).commit_time
    assert committed
    assert write.batch_commit_write_streams(request=commit_request).commit_time == committed
    assert visible() == ["row0", "row1", "row2", "row3"]
    session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=parent, data_format=stream.DataFormat.ARROW, read_options=stream.ReadSession.TableReadOptions(selected_fields=["NAME"], row_restriction="count > 0")), max_stream_count=1)
    rows = read.read_rows(session.streams[0].name, offset=1).rows(session).to_arrow().to_pylist()
    assert len(rows) == 2 and {r["name"] for r in rows}.issubset({"row1", "row2", "row3"})
    quoted_session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=parent, data_format=stream.DataFormat.ARROW, read_options=stream.ReadSession.TableReadOptions(row_restriction='name = "row2"')), max_stream_count=1)
    assert [row["name"] for row in read.read_rows(quoted_session.streams[0].name).rows(quoted_session).to_arrow().to_pylist()] == ["row2"]
    split_session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=parent, data_format=stream.DataFormat.ARROW), max_stream_count=2)
    assert len(split_session.streams) == 2
    first, second = split_session.streams
    children = read.split_read_stream(request=bigquery_storage_v1.types.SplitReadStreamRequest(name=first.name, fraction=0.5))
    assert children.primary_stream.name and children.remainder_stream.name
    first_rows = read.read_rows(children.primary_stream.name).rows(split_session).to_arrow().to_pylist()
    last_rows = read.read_rows(children.remainder_stream.name).rows(split_session).to_arrow().to_pylist()
    second_rows = read.read_rows(second.name).rows(split_session).to_arrow().to_pylist()
    assert sorted(row["name"] for row in first_rows + last_rows + second_rows) == ["row0", "row1", "row2", "row3"]
    assert len(read.read_rows(second.name, offset=1).rows(split_session).to_arrow().to_pylist()) == len(second_rows) - 1
    assert not bq.insert_rows_json(table_id, [{"name":"later", "count":99}])
    assert len(read.read_rows(second.name).rows(split_session).to_arrow().to_pylist()) == len(second_rows)
    import fastavro
    import io
    import json
    avro_session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=parent, data_format=stream.DataFormat.AVRO), max_stream_count=1)
    avro_schema = json.loads(avro_session.avro_schema.schema)
    avro_rows = []
    for response in read.read_rows(avro_session.streams[0].name):
        buf = io.BytesIO(response.avro_rows.serialized_binary_rows)
        avro_rows.extend(fastavro.schemaless_reader(buf, avro_schema) for _ in range(response.row_count))
    assert sorted(row["name"] for row in avro_rows) == ["later", "row0", "row1", "row2", "row3"]
    nested_table = f"{project}.{dataset_id}.nested"
    nested_schema = [bigquery.SchemaField("profile", "RECORD", fields=[bigquery.SchemaField("city", "STRING"), bigquery.SchemaField("scores", "INTEGER", mode="REPEATED")])]
    bq.create_table(bigquery.Table(nested_table, schema=nested_schema))
    assert not bq.insert_rows_json(nested_table, [{"profile": {"city": "Haifa", "scores": [1, 2]}}])
    nested_parent = f"projects/{project}/datasets/{dataset_id}/tables/nested"
    nested_session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=nested_parent, data_format=stream.DataFormat.AVRO), max_stream_count=1)
    nested_avro_schema = json.loads(nested_session.avro_schema.schema)
    nested_rows = []
    for response in read.read_rows(nested_session.streams[0].name):
        buf = io.BytesIO(response.avro_rows.serialized_binary_rows)
        nested_rows.extend(fastavro.schemaless_reader(buf, nested_avro_schema) for _ in range(response.row_count))
    assert nested_rows == [{"profile": {"city": "Haifa", "scores": [1, 2]}}]
    assert not bq.insert_rows_json(nested_table, [{"profile": None}])
    projected = read.create_read_session(
        parent=f"projects/{project}",
        read_session=stream.ReadSession(
            table=nested_parent,
            data_format=stream.DataFormat.ARROW,
            read_options=stream.ReadSession.TableReadOptions(
                selected_fields=["Profile.SCORES"], sample_percentage=100,
            ),
        ),
        max_stream_count=1,
    )
    rows = read.read_rows(projected.streams[0].name).rows(projected).to_arrow().to_pylist()
    assert rows == [{"profile": {"scores": [1, 2]}}, {"profile": None}]
    money = f"{project}.{dataset_id}.money"
    bq.create_table(bigquery.Table(money, schema=[bigquery.SchemaField("amount", "BIGNUMERIC")]))
    money_parent = f"projects/{project}/datasets/{dataset_id}/tables/money"
    target = write.get_write_stream(name=money_parent + "/streams/_default")
    assert target.table_schema.fields[0].type_.name == "BIGNUMERIC"
    amount = Decimal("-12345678901234567890123456789012345678.12345678901234567890123456789012345678")
    batch = pa.record_batch([pa.array([amount, None], type=pa.decimal256(76, 38))], names=["amount"])
    request = storage.AppendRowsRequest(
        write_stream=target.name,
        arrow_rows=storage.AppendRowsRequest.ArrowData(
            writer_schema={"serialized_schema": batch.schema.serialize().to_pybytes()},
            rows={"serialized_record_batch": batch.serialize().to_pybytes()},
        ),
    )
    assert not next(iter(write.append_rows(iter([request])))).error.code
    assert [r.amount for r in bq.list_rows(money)] == [amount, None]
    for fmt in (stream.DataFormat.ARROW, stream.DataFormat.AVRO):
        session = read.create_read_session(
            parent=f"projects/{project}",
            read_session=stream.ReadSession(table=money_parent, data_format=fmt),
            max_stream_count=1,
        )
        responses = read.read_rows(session.streams[0].name)
        if fmt == stream.DataFormat.ARROW:
            values = responses.rows(session).to_arrow().column("amount").to_pylist()
        else:
            schema = json.loads(session.avro_schema.schema)
            values = []
            for response in responses:
                buf = io.BytesIO(response.avro_rows.serialized_binary_rows)
                values.extend(fastavro.schemaless_reader(buf, schema)["amount"] for _ in range(response.row_count))
        assert values == [amount, None], values
    print("Python Storage streams E2E passed")
finally:
    bq.delete_dataset(dataset.reference, delete_contents=True, not_found_ok=True)
    channel.close()
