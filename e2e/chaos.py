# /// script
# dependencies = ["google-cloud-bigquery", "google-cloud-bigquery-storage", "google-auth", "grpcio", "protobuf", "requests"]
# ///
"""Exercise failure recovery against isolated local servers."""

import datetime
import json
import socket
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

import grpc
import requests
from google.api_core.client_options import ClientOptions
from google.api_core.exceptions import BadRequest, NotFound
from google.auth.credentials import AnonymousCredentials
from google.cloud import bigquery, bigquery_storage_v1
from google.cloud.bigquery_storage_v1.types import protobuf, storage, stream
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from run import server

PROJECT = "chaos"
TABLE = "chaos.d.items"
PARENT = "projects/chaos/datasets/d/tables/items"


def clients(env):
    bq = bigquery.Client(
        project=PROJECT,
        credentials=AnonymousCredentials(),
        client_options=ClientOptions(api_endpoint=env["BIGQUERY_ENDPOINT"]),
    )
    channel = grpc.insecure_channel(env["BIGQUERY_STORAGE_ENDPOINT"])
    write = bigquery_storage_v1.BigQueryWriteClient(
        transport=bigquery_storage_v1.services.big_query_write.transports.BigQueryWriteGrpcTransport(
            channel=channel
        )
    )
    read = bigquery_storage_v1.BigQueryReadClient(
        transport=bigquery_storage_v1.services.big_query_read.transports.BigQueryReadGrpcTransport(
            channel=channel
        )
    )
    return bq, channel, write, read


def names(bq):
    return sorted(row.name for row in bq.query(f"SELECT name FROM `{TABLE}`").result(timeout=10))


def upload_interrupt(env):
    url = env["BIGQUERY_ENDPOINT"] + "/upload/bigquery/v2/projects/chaos/jobs?uploadType=resumable"
    job = {
        "configuration": {
            "load": {
                "destinationTable": {"projectId": "chaos", "datasetId": "d", "tableId": "upload"},
                "schema": {"fields": [{"name": "name", "type": "STRING"}, {"name": "n", "type": "INTEGER"}]},
                "sourceFormat": "CSV",
            }
        }
    }
    initial = requests.post(url, json=job, timeout=5)
    assert initial.status_code == 200, initial.text
    location = initial.headers["Location"]
    parsed = urlsplit(location)
    with socket.create_connection((parsed.hostname, parsed.port), timeout=5) as conn:
        conn.sendall(
            f"PUT {parsed.path} HTTP/1.1\r\nHost: {parsed.netloc}\r\nContent-Length: 6\r\nContent-Range: bytes 0-5/6\r\n\r\nfo".encode()
        )
    probe = requests.put(
        location, headers={"Content-Range": "bytes */6"}, data=b"", timeout=5, allow_redirects=False
    )
    assert probe.status_code == 308 and "Range" not in probe.headers, (probe.status_code, probe.text)
    first = requests.put(
        location, headers={"Content-Range": "bytes 0-2/6"}, data=b"foo", timeout=5, allow_redirects=False
    )
    assert first.status_code == 308 and first.headers["Range"] == "bytes=0-2"
    retry = requests.put(
        location, headers={"Content-Range": "bytes 0-2/6"}, data=b"foo", timeout=5, allow_redirects=False
    )
    assert retry.status_code == 308 and retry.headers["Range"] == "bytes=0-2"
    bad = requests.put(
        location, headers={"Content-Range": "bytes 3-5/5"}, data=b",1\n", timeout=5, allow_redirects=False
    )
    assert bad.status_code == 400
    probe = requests.put(
        location, headers={"Content-Range": "bytes */6"}, data=b"", timeout=5, allow_redirects=False
    )
    assert probe.status_code == 308 and probe.headers["Range"] == "bytes=0-2"
    done = requests.put(
        location, headers={"Content-Range": "bytes 3-5/6"}, data=b",1\n", timeout=5, allow_redirects=False
    )
    assert done.status_code == 200 and "errorResult" not in done.json()["status"], done.text


def multipart_boundary(env, bq):
    boundary = "chaos-boundary"
    job = {
        "configuration": {
            "load": {
                "destinationTable": {"datasetId": "d", "tableId": "multipart"},
                "schema": {"fields": [{"name": "name", "type": "STRING"}]},
                "sourceFormat": "CSV",
            }
        }
    }
    content = (
        f"--{boundary}\r\nContent-Type: application/json\r\n\r\n"
        + json.dumps(job)
        + f"\r\n--{boundary}\r\nContent-Type: text/csv\r\n\r\ninside--{boundary}suffix\n\r\n--{boundary}--\r\n"
    ).encode()
    response = requests.post(
        env["BIGQUERY_ENDPOINT"] + "/upload/bigquery/v2/projects/chaos/jobs?uploadType=multipart",
        headers={"Content-Type": f"multipart/related; boundary={boundary}"},
        data=content,
        timeout=5,
    )
    assert response.status_code == 200 and "errorResult" not in response.json()["status"], response.text
    assert [row.name for row in bq.list_rows("chaos.d.multipart")] == [f"inside--{boundary}suffix"]


def retry_stream(write, bq):
    desc = descriptor_pb2.DescriptorProto(name="Row")
    desc.field.add(name="name", number=1, label=1, type=9)
    pool = descriptor_pool.DescriptorPool()
    pool.Add(descriptor_pb2.FileDescriptorProto(name="chaos.proto", syntax="proto2", message_type=[desc]))
    row = message_factory.GetMessageClass(pool.FindMessageTypeByName("Row"))
    pending = write.create_write_stream(
        parent=PARENT, write_stream=stream.WriteStream(type=stream.WriteStream.Type.PENDING), timeout=5
    )

    def request(offset, name):
        payload = storage.AppendRowsRequest.ProtoData(
            writer_schema=protobuf.ProtoSchema(proto_descriptor=desc),
            rows=protobuf.ProtoRows(serialized_rows=[row(name=name).SerializeToString()]),
        )
        return storage.AppendRowsRequest(write_stream=pending.name, offset=offset, proto_rows=payload)

    first = write.append_rows(iter([request(0, "grpc0")]), timeout=5)
    assert next(first).append_result.offset == 0
    first.cancel()
    bad_payload = storage.AppendRowsRequest.ProtoData(
        writer_schema=protobuf.ProtoSchema(proto_descriptor=desc),
        rows=protobuf.ProtoRows(serialized_rows=[b"\xff"]),
    )
    invalid = storage.AppendRowsRequest(write_stream=pending.name, offset=1, proto_rows=bad_payload)
    responses = iter(
        write.append_rows(
            iter([request(0, "grpc0"), request(2, "gap"), invalid, request(1, "grpc1")]), timeout=5
        )
    )
    assert next(responses).error.code == 6
    assert next(responses).error.code == 11
    assert next(responses).error.code == 3
    assert next(responses).append_result.offset == 1
    assert "grpc0" not in names(bq)
    assert write.finalize_write_stream(name=pending.name, timeout=5).row_count == 2
    commit = storage.BatchCommitWriteStreamsRequest(parent=PARENT, write_streams=[pending.name])
    timestamp = write.batch_commit_write_streams(request=commit, timeout=5).commit_time
    assert write.batch_commit_write_streams(request=commit, timeout=5).commit_time == timestamp
    assert names(bq).count("grpc0") == names(bq).count("grpc1") == 1
    pending = write.create_write_stream(
        parent=PARENT, write_stream=stream.WriteStream(type=stream.WriteStream.Type.PENDING), timeout=5
    )
    assert next(iter(write.append_rows(iter([request(0, "orphan")]), timeout=5))).append_result.offset == 0
    return pending.name


def run():
    with tempfile.TemporaryDirectory() as directory:
        db, exports = str(Path(directory) / "state.duckdb"), str(Path(directory) / "objects")
        with server(database=db, export_dir=exports) as (env, process):
            bq, channel, write, read = clients(env)
            bq.create_dataset(bigquery.Dataset("chaos.d"), timeout=5)
            schema = [
                bigquery.SchemaField("name", "STRING"),
                bigquery.SchemaField("payload", "BYTES"),
                bigquery.SchemaField("attrs", "JSON"),
                bigquery.SchemaField(
                    "parts",
                    "RECORD",
                    mode="REPEATED",
                    fields=[
                        bigquery.SchemaField("id", "STRING"),
                        bigquery.SchemaField("n", "INTEGER"),
                        bigquery.SchemaField("at", "TIMESTAMP"),
                    ],
                ),
            ]
            table = bq.create_table(bigquery.Table(TABLE, schema=schema), timeout=5)
            binary = b"\x00\x01\x02\x03\x04\x05\x06\x07"
            assert not bq.insert_rows(
                table,
                [
                    {
                        "name": "mixed",
                        "payload": binary,
                        "attrs": {"key": "value"},
                        "parts": [
                            {
                                "id": "p",
                                "n": 7,
                                "at": datetime.datetime(2024, 2, 29, 12, 34, 56, 123456, tzinfo=datetime.UTC),
                            }
                        ],
                    }
                ],
                timeout=5,
            )
            mixed = next(iter(bq.query(f"SELECT * FROM `{TABLE}`").result(timeout=10)))
            assert (
                mixed.payload == binary
                and mixed.attrs == {"key": "value"}
                and mixed.parts
                == [
                    {
                        "id": "p",
                        "n": 7,
                        "at": datetime.datetime(2024, 2, 29, 12, 34, 56, 123456, tzinfo=datetime.UTC),
                    }
                ]
            ), mixed
            sql = f"EXPORT DATA OPTIONS(uri='gs://test/nested-*.json',format='JSON',overwrite=true) AS SELECT * FROM `{TABLE}`"
            bq.query(sql).result(timeout=10)
            output = json.loads((Path(exports) / "test/nested-000000000000.json").read_text())
            assert isinstance(output["parts"], list) and output["parts"][0]["n"] == "7"
            errors = bq.insert_rows_json(table, [{"name": "good"}, {"name": "bad", "unknown": 1}], timeout=5)
            assert errors and names(bq) == ["mixed"]
            bad_config = bigquery.LoadJobConfig(
                schema=schema, write_disposition=bigquery.WriteDisposition.WRITE_TRUNCATE
            )
            try:
                bq.load_table_from_json(
                    [{"name": "bad", "payload": "not-base64!"}], table, job_config=bad_config
                ).result(timeout=10)
                raise AssertionError("bad load succeeded")
            except BadRequest:
                pass
            assert names(bq) == ["mixed"]
            assert not any(t.table_id.startswith("_bq_stage_") for t in bq.list_tables("chaos.d"))
            upload_interrupt(env)
            multipart_boundary(env, bq)
            try:
                bq.query(
                    "EXPORT DATA OPTIONS(uri='gs://test/../escape-*.json',format='JSON') AS SELECT 1 AS n"
                ).result(timeout=10)
                raise AssertionError("invalid export succeeded")
            except BadRequest:
                pass
            assert not (Path(directory) / "escape-000000000000.json").exists()
            assert names(bq) == ["mixed"]
            assert [(row.name, row.n) for row in bq.list_rows("chaos.d.upload")] == [("foo", 1)]
            orphan = retry_stream(write, bq)
            session = read.create_read_session(
                parent="projects/chaos",
                read_session=stream.ReadSession(table=PARENT, data_format=stream.DataFormat.ARROW),
                max_stream_count=1,
                timeout=5,
            )
            assert session.streams
            channel.close()
            process.kill()
            process.wait(timeout=5)
        with server(database=db, export_dir=exports) as (env, _):
            bq, channel, write, _ = clients(env)
            try:
                write.get_write_stream(name=orphan, timeout=5)
                raise AssertionError("uncommitted stream survived restart")
            except grpc.RpcError as exc:
                assert exc.code() == grpc.StatusCode.NOT_FOUND
            except NotFound:
                pass
            assert names(bq) == ["grpc0", "grpc1", "mixed"]
            mixed = next(
                iter(
                    bq.query(f"SELECT payload, attrs, parts FROM `{TABLE}` WHERE name='mixed'").result(
                        timeout=10
                    )
                )
            )
            assert (
                mixed.payload == binary
                and mixed.attrs == {"key": "value"}
                and mixed.parts
                == [
                    {
                        "id": "p",
                        "n": 7,
                        "at": datetime.datetime(2024, 2, 29, 12, 34, 56, 123456, tzinfo=datetime.UTC),
                    }
                ]
            )
            assert [(row.name, row.n) for row in bq.list_rows("chaos.d.upload")] == [("foo", 1)]
            channel.close()
    print("Recovery and failure-isolation tests passed")


if __name__ == "__main__":
    run()
