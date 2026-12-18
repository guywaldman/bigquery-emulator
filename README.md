# bigquery-emulator

A local BigQuery emulator backed by DuckDB. Use it with trusted clients and SQL. REST and Storage gRPC are plaintext and unauthenticated.

```sh
cargo run --locked --release -- --database local.duckdb
```

Omit `--database` for in-memory state. The default build compiles DuckDB from source and needs a C++ compiler.

```sh
docker build -t bigquery-emulator .
docker run --rm -p 127.0.0.1:9050:9050 -p 127.0.0.1:9060:9060 bigquery-emulator
```

## Supported flows

- REST at `http://127.0.0.1:9050/bigquery/v2` supports creating, listing, fetching and deleting datasets and tables, `tabledata.insertAll`, `tabledata.list`, queries, query results and extract jobs.
- Storage v1 at `127.0.0.1:9060` supports a single Arrow read stream per session and default-stream writes with protobuf or Arrow batches. Reads execute against current data.
- SQL runs in DuckDB with translation for BigQuery table references and parameters. GoogleSQL coverage is partial. Use flat schemas. JSON query results are limited to 10 MiB before REST encoding. Jobs run synchronously and history is in memory.

## Exports

Extract jobs and `EXPORT DATA` write `gs://bucket/key` under `--export-dir` (default `./exports`). Set `--storage-emulator-host http://127.0.0.1:4443` or `STORAGE_EMULATOR_HOST` to upload to an existing bucket on a GCS emulator. A wildcard produces a single shard numbered `000000000000`.

```sql
EXPORT DATA OPTIONS(
  uri='gs://reports/totals-*.parquet', format='PARQUET', compression='ZSTD'
) AS SELECT 42 AS total
```

| Format | Optional compression |
| --- | --- |
| CSV, newline-delimited JSON | GZIP |
| Avro (primitive fields) | DEFLATE, SNAPPY |
| Parquet | SNAPPY, GZIP, ZSTD |

## Build and test

All API and export features are enabled by default. Select a subset with `--no-default-features --features bundled,rest,csv,gzip`. Available features are `rest`, `grpc`, `csv`, `json`, `avro`, `parquet`, `gzip` and `gcs`. For dynamic linking, omit `bundled` from your feature list and point `DUCKDB_LIB_DIR` and `DUCKDB_INCLUDE_DIR` at DuckDB 2.0.0.

```sh
cargo test --locked --workspace
python3 e2e/run.py
```

The SDK suite starts an isolated server and runs [Python](e2e/python.py), [Go](e2e/go/e2e_test.go) and [Rust](e2e/rust/src/main.rs) clients. It requires uv, Go and Cargo.

Run `scripts/sync-apis.sh` to refresh the [REST discovery document](https://bigquery.googleapis.com/$discovery/rest?version=v2) and [Storage v1 protos](https://github.com/googleapis/googleapis/tree/master/google/cloud/bigquery/storage/v1). Cargo generates REST route metadata and gRPC bindings from the vendored files.
