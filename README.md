# bigquery-emulator

A local BigQuery emulator backed by DuckDB, with REST and Storage gRPC APIs. It implements a subset of BigQuery. See the [reference](docs/reference.md) for supported features and limitations.

```sh
cargo run --locked --release -- --database local.duckdb
```

Omit `--database` for in-memory state. The default build compiles DuckDB and requires a C++ compiler. REST listens at `http://127.0.0.1:9050/bigquery/v2/` and Storage gRPC at `127.0.0.1:9060`. Run `target/release/bigquery-emulator --help` for options.

```sh
curl -sS http://127.0.0.1:9050/bigquery/v2/projects/demo/queries \
  -H 'Content-Type: application/json' \
  -d '{"query":"SELECT 42 AS answer","useLegacySql":false}'
```

```sh
docker build -t bigquery-emulator .
docker run --rm -p 127.0.0.1:9050:9050 -p 127.0.0.1:9060:9060 bigquery-emulator
```

The default `full` build includes REST and Storage gRPC. The `slim` feature includes REST and common local file formats.

Use trusted clients and SQL. Listeners are plaintext and anonymous by default. `BQ_EMULATOR_TOKEN` enables a shared bearer token. IAM is not enforced. See the [security policy](SECURITY.md) before exposing a listener.

Run `cargo test --locked --workspace` for Rust tests or `python3 e2e/run.py` for SDK tests. See the [reference](docs/reference.md) for prerequisites, feature flags and further tests, and [releasing](docs/releasing.md) for release setup.
