# /// script
# dependencies = ["google-cloud-bigquery", "google-auth", "pyarrow", "fastavro", "python-snappy"]
# ///
import csv
import gzip
import json
import os
import pathlib
import uuid

import fastavro
import pyarrow.parquet as parquet
from google.api_core import exceptions
from google.api_core.client_options import ClientOptions
from google.auth.credentials import AnonymousCredentials
from google.cloud import bigquery

client = bigquery.Client(
    project="e2e", credentials=AnonymousCredentials(),
    client_options=ClientOptions(api_endpoint=os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")),
)
bucket = "export-" + uuid.uuid4().hex
root = pathlib.Path(os.environ.get("EXPORT_DIR", "exports")) / bucket
number = 9223372036854775807
query = f"SELECT CAST({number} AS BIGINT) AS id, 'Ada' AS name"
formats = {
    "CSV": ["NONE", "GZIP"],
    "JSON": ["NONE", "GZIP"],
    "NEWLINE_DELIMITED_JSON": ["NONE", "GZIP"],
    "AVRO": ["NONE", "UNCOMPRESSED", "DEFLATE", "SNAPPY"],
    "PARQUET": ["NONE", "UNCOMPRESSED", "SNAPPY", "GZIP", "ZSTD"],
}


def export(fmt, codec, name, sql=query, uri=None):
    uri = uri or f"gs://{bucket}/{name}-*.out"
    statement = f"EXPORT DATA OPTIONS(uri='{uri}', format='{fmt}', compression='{codec}', header=true) AS {sql}"
    client.query(statement).result()
    return root / f"{name}-000000000000.out"


def read(path, fmt, codec):
    if fmt == "PARQUET":
        file = parquet.ParquetFile(path)
        if file.metadata.num_row_groups:
            actual = file.metadata.row_group(0).column(0).compression
            assert actual == ("UNCOMPRESSED" if codec in ("NONE", "UNCOMPRESSED") else codec), (path, actual)
        return file.read().to_pylist()
    if fmt == "AVRO":
        with path.open("rb") as file:
            reader = fastavro.reader(file)
            assert reader.codec == {"NONE": "null", "UNCOMPRESSED": "null", "DEFLATE": "deflate", "SNAPPY": "snappy"}[codec]
            return list(reader)
    opener = gzip.open if codec == "GZIP" else open
    with opener(path, "rt", newline="") as file:
        if fmt == "CSV":
            return [{"id": int(row["id"]), "name": row["name"]} for row in csv.DictReader(file)]
        rows = [json.loads(line) for line in file]
        for row in rows:
            assert isinstance(row["id"], str)
            row["id"] = int(row["id"])
        return rows


for fmt, codecs in formats.items():
    for codec in codecs:
        name = f"{fmt.lower()}-{codec.lower()}"
        path = export(fmt, codec, name)
        assert path.is_file(), path
        assert read(path, fmt, codec) == [{"id": number, "name": "Ada"}], (fmt, codec)
        empty = export(fmt, codec, name + "-empty", query + " WHERE FALSE")
        assert read(empty, fmt, codec) == [], (fmt, codec, "empty")

for fmt, codec in [("CSV", "SNAPPY"), ("JSON", "DEFLATE"), ("AVRO", "GZIP"), ("PARQUET", "DEFLATE")]:
    try:
        export(fmt, codec, f"invalid-{fmt}")
    except exceptions.GoogleAPICallError:
        pass
    else:
        raise AssertionError(f"{fmt}/{codec} should fail")
    assert not (root / f"invalid-{fmt}-000000000000.out").exists()

for uri in [f"gs://{bucket}/no-wildcard", f"gs://{bucket}/two-*-*.out"]:
    try:
        export("CSV", "NONE", "unused", uri=uri)
    except exceptions.GoogleAPICallError:
        pass
    else:
        raise AssertionError(f"invalid wildcard accepted: {uri}")
print("Python EXPORT DATA E2E passed")
