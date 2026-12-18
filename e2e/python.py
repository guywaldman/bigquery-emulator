# /// script
# dependencies = ["google-cloud-bigquery", "google-cloud-bigquery-storage", "google-auth", "protobuf", "pyarrow", "fastavro"]
# ///
import os
import io
import json
import fastavro
import datetime
import decimal
import pathlib
import uuid
import grpc
import pyarrow as pa

from google.api_core.client_options import ClientOptions
from google.api_core.exceptions import InvalidArgument
from google.auth.credentials import AnonymousCredentials
from google.cloud import bigquery, bigquery_storage_v1
from google.cloud.bigquery_storage_v1.types import storage, stream, protobuf, arrow
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory

project = "e2e"
dataset_id = "d_" + uuid.uuid4().hex
credentials = AnonymousCredentials()
bq = bigquery.Client(project=project, credentials=credentials, client_options=ClientOptions(api_endpoint=os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")))
endpoint = os.environ.get("BIGQUERY_STORAGE_ENDPOINT", "127.0.0.1:9060")
options = ClientOptions(api_endpoint=endpoint)
channel = grpc.insecure_channel(endpoint)
read = bigquery_storage_v1.BigQueryReadClient(transport=bigquery_storage_v1.services.big_query_read.transports.BigQueryReadGrpcTransport(channel=channel))
write = bigquery_storage_v1.BigQueryWriteClient(transport=bigquery_storage_v1.services.big_query_write.transports.BigQueryWriteGrpcTransport(channel=channel))
dataset = bq.create_dataset(bigquery.Dataset(f"{project}.{dataset_id}"))
table_id = f"{project}.{dataset_id}.items"
try:
    table = bq.create_table(bigquery.Table(table_id, schema=[bigquery.SchemaField("name", "STRING"), bigquery.SchemaField("count", "INTEGER")]))
    assert bq.get_dataset(dataset.reference).dataset_id == dataset_id
    assert bq.get_table(table_id).table_id == "items"
    assert not bq.insert_rows_json(table, [{"name": "Ada", "count": 1}])
    result = list(bq.query(f"SELECT name, count FROM `{table_id}`").result())
    assert [(r.name, r.count) for r in result] == [("Ada", 1)]
    snapshot_job = bq.query(f"SELECT name, count + n AS count FROM `{table_id}` CROSS JOIN UNNEST([0, 1, 2]) AS n ORDER BY count")
    expected_snapshot = [(r.name, r.count) for r in snapshot_job.result()]
    assert expected_snapshot == [("Ada", 1), ("Ada", 2), ("Ada", 3)]
    destination = snapshot_job.destination
    assert destination is not None
    assert not bq.insert_rows_json(table, [{"name": "after", "count": 10}])
    destination_name = f"projects/{destination.project}/datasets/{destination.dataset_id}/tables/{destination.table_id}"
    for fmt in (stream.DataFormat.ARROW, stream.DataFormat.AVRO):
        snapshot_session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=destination_name, data_format=fmt), max_stream_count=1)
        if fmt == stream.DataFormat.ARROW:
            rows = read.read_rows(snapshot_session.streams[0].name, offset=1).rows(snapshot_session).to_arrow().to_pylist()
        else:
            schema = json.loads(snapshot_session.avro_schema.schema)
            rows = []
            for response in read.read_rows(snapshot_session.streams[0].name, offset=1):
                buf = io.BytesIO(response.avro_rows.serialized_binary_rows)
                rows.extend(fastavro.schemaless_reader(buf, schema) for _ in range(response.row_count))
        assert [(r["name"], r["count"]) for r in rows] == expected_snapshot[1:]
    for percent in (0.0, 50.0, 100.0):
        sampled = read.create_read_session(
            parent=f"projects/{project}",
            read_session=stream.ReadSession(table=destination_name, data_format=stream.DataFormat.ARROW,
                read_options=stream.ReadSession.TableReadOptions(sample_percentage=percent)),
            max_stream_count=1,
        )
        def read_sample():
            return [(r["name"], r["count"]) for r in read.read_rows(sampled.streams[0].name).rows(sampled).to_arrow().to_pylist()]
        sample = read_sample()
        assert sample == read_sample() and all(r in expected_snapshot for r in sample)
        if percent == 0.0:
            assert sample == []
        elif percent == 100.0:
            assert sample == expected_snapshot
    bq.query(f"DELETE FROM `{table_id}` WHERE name = 'after'").result()
    other = bq.create_dataset(f"{project}.{dataset_id}_other")
    try:
        bq.create_dataset(other.reference, exists_ok=True)
        twin = bq.create_table(bigquery.Table(other.table("items"), schema=table.schema))
        assert not bq.insert_rows_json(twin, [{"name": "Lin", "count": 2}])
        for resource, expected_name in [(table, "Ada"), (twin, "Lin")]:
            assert [row.name for row in bq.list_rows(resource)] == [expected_name]
    finally:
        bq.delete_dataset(other.reference, delete_contents=True)

    typed_id = f"{project}.{dataset_id}.typed"
    typed_schema = [
        bigquery.SchemaField(name, typ)
        for name, typ in [
            ("bytes_value", "BYTES"),
            ("timestamp_value", "TIMESTAMP"),
            ("numeric_value", "NUMERIC"),
            ("date_value", "DATE"),
            ("datetime_value", "DATETIME"),
            ("bool_value", "BOOL"),
        ]
    ]
    typed = bq.create_table(bigquery.Table(typed_id, schema=typed_schema))
    assert not bq.insert_rows_json(typed, [{
        "bytes_value": "AP8BYWJj",
        "timestamp_value": "2024-01-02T03:04:05.123456Z",
        "numeric_value": "12345678901234567890123456789.123456789",
        "date_value": "2024-01-02",
        "datetime_value": "2024-01-02T03:04:05.123456",
        "bool_value": True,
    }])
    expected = (
        b"\x00\xff\x01abc",
        datetime.datetime(2024, 1, 2, 3, 4, 5, 123456, tzinfo=datetime.timezone.utc),
        decimal.Decimal("12345678901234567890123456789.123456789"),
        datetime.date(2024, 1, 2),
        datetime.datetime(2024, 1, 2, 3, 4, 5, 123456),
        True,
    )
    assert tuple(next(iter(bq.list_rows(typed)))) == expected
    assert tuple(next(iter(bq.query(f"SELECT * FROM `{typed_id}`").result()))) == expected

    descriptor = descriptor_pb2.DescriptorProto(name="Row")
    descriptor.field.add(name="name", number=1, label=1, type=9)
    descriptor.field.add(name="count", number=2, label=1, type=3)
    file = descriptor_pb2.FileDescriptorProto(name="row.proto", syntax="proto2", message_type=[descriptor])
    pool = descriptor_pool.DescriptorPool()
    pool.Add(file)
    row_type = message_factory.GetMessageClass(pool.FindMessageTypeByName("Row"))
    name = f"projects/{project}/datasets/{dataset_id}/tables/items"
    request = storage.AppendRowsRequest(write_stream=name + "/streams/_default", proto_rows=storage.AppendRowsRequest.ProtoData(writer_schema=protobuf.ProtoSchema(proto_descriptor=descriptor), rows=protobuf.ProtoRows(serialized_rows=[row_type(name="Grace", count=2).SerializeToString()])))
    response = next(write.append_rows(iter([request])))
    assert not response.error.message, response.error

    session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=name, data_format=stream.DataFormat.ARROW), max_stream_count=1)
    rows = read.read_rows(session.streams[0].name).rows(session).to_arrow().to_pylist()
    assert sorted((r["name"], r["count"]) for r in rows) == [("Ada", 1), ("Grace", 2)]

    compressed_table = f"{project}.{dataset_id}.compressed"
    bq.create_table(bigquery.Table(compressed_table, schema=[bigquery.SchemaField("value", "STRING")]))
    assert not bq.insert_rows_json(compressed_table, [{"value": "repeated text " * 100} for _ in range(50)])
    compressed_name = f"projects/{project}/datasets/{dataset_id}/tables/compressed"
    read_options = stream.ReadSession.TableReadOptions
    baseline = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=compressed_name, data_format=stream.DataFormat.ARROW), max_stream_count=1)
    baseline_size = sum(len(r.arrow_record_batch.serialized_record_batch) for r in read.read_rows(baseline.streams[0].name))
    for codec in (arrow.ArrowSerializationOptions.CompressionCodec.LZ4_FRAME, arrow.ArrowSerializationOptions.CompressionCodec.ZSTD):
        options = read_options(arrow_serialization_options=arrow.ArrowSerializationOptions(buffer_compression=codec))
        session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=compressed_name, data_format=stream.DataFormat.ARROW, read_options=options), max_stream_count=1)
        responses = list(read.read_rows(session.streams[0].name))
        assert sum(len(r.arrow_record_batch.serialized_record_batch) for r in responses) < baseline_size
        rows = read.read_rows(session.streams[0].name).rows(session).to_arrow().to_pylist()
        assert len(rows) == 50 and all(row["value"] == "repeated text " * 100 for row in rows)
    for fmt in (stream.DataFormat.ARROW, stream.DataFormat.AVRO):
        options = read_options(response_compression_codec=read_options.ResponseCompressionCodec.RESPONSE_COMPRESSION_CODEC_LZ4)
        session = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=compressed_name, data_format=fmt, read_options=options), max_stream_count=1)
        responses = list(read.read_rows(session.streams[0].name))
        assert responses and all(response.uncompressed_byte_size > 0 for response in responses)
        rows = []
        for response in responses:
            data = response.arrow_record_batch.serialized_record_batch if fmt == stream.DataFormat.ARROW else response.avro_rows.serialized_binary_rows
            data = pa.decompress(data, decompressed_size=response.uncompressed_byte_size, codec="lz4_raw")
            if fmt == stream.DataFormat.ARROW:
                schema = pa.ipc.read_schema(pa.BufferReader(session.arrow_schema.serialized_schema))
                rows.extend(pa.ipc.read_record_batch(pa.BufferReader(data), schema).to_pylist())
            else:
                buf = io.BytesIO(data.to_pybytes())
                rows.extend(fastavro.schemaless_reader(buf, json.loads(session.avro_schema.schema)) for _ in range(response.row_count))
        assert len(rows) == 50 and all(row["value"] == "repeated text " * 100 for row in rows)
    small_options = read_options(response_compression_codec=2, row_restriction="name = 'Ada'")
    small = read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=name, data_format=stream.DataFormat.AVRO, read_options=small_options), max_stream_count=1)
    response = next(iter(read.read_rows(small.streams[0].name)))
    assert response.uncompressed_byte_size == -1
    assert fastavro.schemaless_reader(io.BytesIO(response.avro_rows.serialized_binary_rows), json.loads(small.avro_schema.schema))["name"] == "Ada"
    for options in (
        read_options(response_compression_codec=99),
        read_options(arrow_serialization_options=arrow.ArrowSerializationOptions(buffer_compression=99)),
        read_options(response_compression_codec=2, arrow_serialization_options=arrow.ArrowSerializationOptions(buffer_compression=1)),
        read_options(avro_serialization_options={}),
    ):
        try:
            read.create_read_session(parent=f"projects/{project}", read_session=stream.ReadSession(table=compressed_name, data_format=stream.DataFormat.ARROW, read_options=options), max_stream_count=1)
            raise AssertionError("invalid compression options accepted")
        except InvalidArgument:
            pass
    job = bq.extract_table(table_id, "gs://e2e-bucket/items.csv", job_config=bigquery.ExtractJobConfig(destination_format="CSV"))
    job.result()
    export = pathlib.Path(os.environ.get("EXPORT_DIR", "exports")) / "e2e-bucket" / "items.csv"
    assert "Ada" in export.read_text() and "Grace" in export.read_text()
    print("Python SDK E2E passed")
finally:
    bq.delete_dataset(dataset.reference, delete_contents=True, not_found_ok=True)
