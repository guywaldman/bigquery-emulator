# bigquery-emulator

A local BigQuery emulator backed by DuckDB. REST listens on `http://127.0.0.1:9050/bigquery/v2/` and Storage gRPC on `127.0.0.1:9060`.

```sh
cargo run --locked --release -- --database local.duckdb
```

Omit `--database` for in-memory state. The default build compiles DuckDB from source and needs a C++ compiler.

Use trusted clients and SQL. Both listeners use plaintext and accept anonymous requests by default. Set `BQ_EMULATOR_TOKEN` to require `Authorization: Bearer <token>` on both. Use a local test token. There is no OAuth verification or IAM enforcement.

```sh
docker build -t bigquery-emulator .
docker run --rm -p 127.0.0.1:9050:9050 -p 127.0.0.1:9060:9060 bigquery-emulator
```

## Supported flows

- List projects and manage datasets, tables, views and SQL scalar routines. Dataset access, partitioning, clustering and expiration are metadata only.
- Insert nested and repeated data with `tabledata.insertAll`, page through rows, run queries and manage query, load, copy and extract jobs. Loads accept multipart and resumable uploads or `gs://` objects.
- Query with GoogleSQL table references, parameters, arrays, structs, joins, window functions and common DDL and DML including `MERGE`. Selected `INFORMATION_SCHEMA` columns are available for `TABLES`, `COLUMNS` and `SCHEMATA`.
- Storage v1 serves one Arrow or Avro read stream per session with projection, row filters and offsets. Reads use current data. Write protobuf or Arrow batches to default, committed, pending or buffered streams.

GoogleSQL translation is partial. Use single quotes for strings. Jobs execute synchronously. Job history and stream state are in memory. JSON query results are limited to 10 MiB before REST encoding. Loads are limited to 64 MiB and 100,000 rows.

## Exports

Extract jobs and `EXPORT DATA` write `gs://bucket/key` under `--export-dir` (default `./exports`). A wildcard produces a single shard numbered `000000000000`. Loads read from the same location. Set `--storage-emulator-host http://127.0.0.1:4443` or `STORAGE_EMULATOR_HOST` to use an existing bucket on a local GCS endpoint.

```sql
EXPORT DATA OPTIONS(
  uri='gs://reports/totals-*.parquet', format='PARQUET', compression='ZSTD'
) AS SELECT 42 AS total
```

| Format | Optional compression |
| --- | --- |
| CSV, newline-delimited JSON | GZIP |
| Avro | DEFLATE, SNAPPY |
| Parquet | SNAPPY, GZIP, ZSTD |

Avro encoding supports booleans, integers, floats, strings, arrays and records. Use Parquet for dates, timestamps and decimals.

## Terraform

Point the Google provider at the REST endpoint, including its trailing slash. The [fixture](e2e/terraform/main.tf) uses a dummy access token.

```hcl
provider "google" {
  project                   = "e2e"
  access_token              = "local-emulator-token"
  big_query_custom_endpoint = "http://127.0.0.1:9050/bigquery/v2/"
}
```

## Build and test

All API and export features are enabled by default. Select a subset with `--no-default-features --features bundled,rest,csv,gzip`. Available features are `rest`, `grpc`, `csv`, `json`, `avro`, `parquet`, `gzip` and `gcs`. For dynamic linking, omit `bundled` from your feature list and point `DUCKDB_LIB_DIR` and `DUCKDB_INCLUDE_DIR` at DuckDB 2.0.0.

```sh
cargo test --locked --workspace
python3 e2e/run.py
```

The SDK suite starts isolated servers and runs [Python](e2e/python.py), [Go](e2e/go/e2e_test.go) and [Rust](e2e/rust/src/main.rs) clients. It requires uv, Go and Cargo. With Terraform on PATH, use `python3 e2e/run.py --terraform` to also test create, update, no-change plans and destroy against a token-protected endpoint.

Run `scripts/sync-apis.sh` to refresh the [REST discovery document](https://bigquery.googleapis.com/$discovery/rest?version=v2) and [Storage v1 protos](https://github.com/googleapis/googleapis/tree/master/google/cloud/bigquery/storage/v1). Cargo generates REST route metadata and gRPC bindings from the vendored files.
