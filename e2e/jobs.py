# /// script
# dependencies = ["google-cloud-bigquery", "google-auth", "pandas", "pyarrow", "requests"]
# ///
import io
import os
import socket
import struct
import time
from urllib.parse import urlsplit
import requests
import uuid
from google.api_core.client_options import ClientOptions
from google.api_core.exceptions import BadRequest
from google.auth.credentials import AnonymousCredentials
from google.cloud import bigquery

project = "jobs-e2e"
client = bigquery.Client(project=project, credentials=AnonymousCredentials(), client_options=ClientOptions(api_endpoint=os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")))
dataset = client.create_dataset(bigquery.Dataset(f"{project}.jobs_{uuid.uuid4().hex[:8]}"))
try:
    table = f"{dataset.full_dataset_id.replace(':', '.')}.loaded"
    schema = [bigquery.SchemaField("name", "STRING"), bigquery.SchemaField("value", "INTEGER")]
    config = bigquery.LoadJobConfig(schema=schema, source_format=bigquery.SourceFormat.CSV)
    job = client.load_table_from_file(io.BytesIO(b"alpha,1\nbeta,2\n"), table, job_config=config)
    job.result()
    dry = bigquery.QueryJobConfig(dry_run=True)
    probe = client.query(f"DELETE FROM `{table}` WHERE TRUE;", job_config=dry)
    assert probe.total_bytes_processed == 0
    assert probe.job_id not in {j.job_id for j in client.list_jobs()}
    try:
        client.query(f"SELECT nonexistent FROM `{table}`", job_config=dry)
    except BadRequest as error:
        assert "Unrecognized name: nonexistent at [1:8]" in str(error), error
    else:
        raise AssertionError("Dry run accepted a missing column")
    regional = client.query("SELECT 1 AS n", location="EU")
    assert client.get_job(regional.job_id, location="EU").location == "EU"
    assert [row.n for row in regional.result()] == [1]
    assert [tuple(row.values()) for row in client.list_rows(table)] == [("alpha", 1), ("beta", 2)]
    append = bigquery.LoadJobConfig(schema=schema, write_disposition=bigquery.WriteDisposition.WRITE_APPEND)
    client.load_table_from_json([{"name":"gamma", "value":3}], table, job_config=append).result()
    copied = table + "_copy"
    client.copy_table(table, copied).result()
    assert len(list(client.list_rows(copied))) == 3
    combined = table + "_combined"
    client.copy_table([table, copied], combined).result()
    assert len(list(client.list_rows(combined))) == 6
    dest = table + "_query"
    query_config = bigquery.QueryJobConfig(destination=dest)
    client.query("SELECT 7 AS value", job_config=query_config).result()
    assert [row.value for row in client.list_rows(dest)] == [7]
    assert job.job_id in {j.job_id for j in client.list_jobs()}
    client.delete_job_metadata(job)
    assert job.job_id not in {j.job_id for j in client.list_jobs()}
    for fmt in (bigquery.DestinationFormat.AVRO, bigquery.DestinationFormat.PARQUET):
        uri = f"gs://jobs-test/{fmt.lower()}-*.data"
        client.extract_table(table, uri, job_config=bigquery.ExtractJobConfig(destination_format=fmt)).result()
        target = f"{table}_{fmt.lower()}"
        client.load_table_from_uri(uri.replace("*", "000000000000"), target, job_config=bigquery.LoadJobConfig(source_format=fmt)).result()
        assert len(list(client.list_rows(target))) == 3
    auto_json = table + "_auto_json"
    client.load_table_from_json([{"label": "z", "count": 12}], auto_json, job_config=bigquery.LoadJobConfig(autodetect=True)).result()
    assert [row.count for row in client.list_rows(auto_json)] == [12]
    auto_csv = table + "_auto_csv"
    auto_config = bigquery.LoadJobConfig(autodetect=True, skip_leading_rows=1, source_format=bigquery.SourceFormat.CSV)
    client.load_table_from_file(io.BytesIO(b"label,count\nz,12\n"), auto_csv, job_config=auto_config).result()
    assert [row.count for row in client.list_rows(auto_csv)] == [12]
    client.load_table_from_file(io.BytesIO(b"again,13\n"), auto_csv).result()
    assert len(list(client.list_rows(auto_csv))) == 2
    nullable_table = table + "_nulls"
    nulls = bigquery.LoadJobConfig(schema=[bigquery.SchemaField("name", "STRING"), bigquery.SchemaField("value", "INTEGER")], null_marker="NULL")
    client.load_table_from_file(io.BytesIO(b"none,NULL\n"), nullable_table, job_config=nulls).result()
    assert next(iter(client.list_rows(nullable_table))).value is None
    nested = table + "_nested"
    nested_schema = [bigquery.SchemaField("events", "RECORD", mode="REPEATED", fields=[bigquery.SchemaField("value", "INTEGER")])]
    client.load_table_from_json([{"events": [{"value": 1}, {"value": 2}]}], nested, job_config=bigquery.LoadJobConfig(schema=nested_schema)).result()
    assert [item["value"] for item in next(iter(client.list_rows(nested))).events] == [1, 2]
    import pandas as pd
    dataframe_table = table + "_dataframe"
    client.load_table_from_dataframe(pd.DataFrame({"name": ["delta"], "value": [9]}), dataframe_table).result()
    assert [row.value for row in client.list_rows(dataframe_table)] == [9]
    trunc = bigquery.LoadJobConfig(schema=schema, write_disposition=bigquery.WriteDisposition.WRITE_TRUNCATE)
    client.load_table_from_json([{"name":"new", "value":4}], table, job_config=trunc).result()
    assert [row.name for row in client.list_rows(table)] == ["new"]
    try:
        client.load_table_from_json([{"name":"bad", "value":"not-an-integer"}], table, job_config=trunc).result()
        raise AssertionError("bad load succeeded")
    except Exception as error:
        assert "bad load succeeded" not in str(error)
    assert [row.name for row in client.list_rows(table)] == ["new"]

    # Drop the connection immediately after the final upload body; probing or retrying must not append twice.
    upload_table = table + "_lost_ack"
    upload_id = "lost_ack_" + uuid.uuid4().hex
    metadata = {"jobReference": {"projectId": project, "jobId": upload_id}, "configuration": {"load": {"destinationTable": {"projectId": project, "datasetId": dataset.dataset_id, "tableId": "loaded_lost_ack"}, "schema": {"fields": [{"name": "name", "type": "STRING"}]}, "sourceFormat": "CSV"}}}
    endpoint = os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")
    start = requests.post(f"{endpoint}/upload/bigquery/v2/projects/{project}/jobs?uploadType=resumable", json=metadata, timeout=5)
    assert start.status_code == 200, start.text
    location = start.headers["Location"]
    parsed = urlsplit(location)
    with socket.create_connection((parsed.hostname, parsed.port), timeout=5) as conn:
        conn.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        conn.sendall(f"PUT {parsed.path} HTTP/1.1\r\nHost: {parsed.netloc}\r\nContent-Length: 6\r\nContent-Range: bytes 0-5/6\r\n\r\nonce!\n".encode())
    deadline = time.monotonic() + 10
    while True:
        probe = requests.put(location, headers={"Content-Range": "bytes */6"}, data=b"", timeout=10, allow_redirects=False)
        if probe.status_code == 200:
            break
        assert probe.status_code == 308, probe.text
        if "Range" not in probe.headers:
            probe = requests.put(location, headers={"Content-Range": "bytes 0-5/6"}, data=b"once!\n", timeout=10, allow_redirects=False)
            if probe.status_code == 200:
                break
            assert probe.status_code == 308, probe.text
        assert time.monotonic() < deadline, "upload did not finish"
        time.sleep(0.05)
    assert probe.json()["jobReference"]["jobId"] == upload_id, probe.text
    retry = requests.put(location, headers={"Content-Range": "bytes 0-5/6"}, data=b"once!\n", timeout=10, allow_redirects=False)
    assert retry.status_code == 200 and retry.json() == probe.json(), retry.text
    assert [row.name for row in client.list_rows(upload_table)] == ["once!"]
finally:
    client.delete_dataset(dataset, delete_contents=True, not_found_ok=True)
