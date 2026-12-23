# bigquery-emulator

A local BigQuery emulator for development and testing, focused on performance and BigQuery compatibility.

[Why use it?](#motivation)

## Binary

**Homebrew**

```sh
brew install guywaldman/tap/bigquery-emulator
```

**Installer**

```sh
curl -fsSL https://github.com/guywaldman/bigquery-emulator/releases/latest/download/install.sh | sh
```

The Linux and macOS installer verifies checksums and installs the full build by default. For the slim build, use `sh -s -- slim`. Add `~/.local/bin` to your `PATH` if needed.

Download archives directly from [GitHub Releases](https://github.com/guywaldman/bigquery-emulator/releases). Builds target Linux and macOS on x86-64 and ARM64, and Windows on x86-64.

## Docker Image

Run the full image.

```sh
docker run --rm -p 127.0.0.1:9050:9050 -p 127.0.0.1:9060:9060 ghcr.io/guywaldman/bigquery-emulator:latest
```

> Use the `slim` tag for the lightweight build.

## Build from Source

Install Rust, Cargo and a C++ compiler, then run

```sh
cargo run --locked --release
```

Build the Docker image with `docker build -t bigquery-emulator .` and substitute `bigquery-emulator` for the image name in the `docker run` command above.

## Builds

| Capability | Full (default) | Slim |
| --- | --- | --- |
| REST, scripting, CSV and newline-delimited JSON with GZIP | Yes | Yes |
| Storage gRPC, Avro and Parquet | Yes | No |
| Local GCS endpoint integration | Yes | No |
| Geography, nonbinary collation and JavaScript routines | Yes | No |

## Run a query

After installing a binary, start it with `bigquery-emulator`. The `docker run` and `cargo run` commands above already start the server. State is in memory by default. Use `bigquery-emulator --database local.db` to persist it. The source command accepts the same options after `--`.

REST listens at `http://127.0.0.1:9050/bigquery/v2/` and Storage gRPC at `127.0.0.1:9060` in the full build.

```sh
curl -sS http://127.0.0.1:9050/bigquery/v2/projects/demo/queries \
  -H 'Content-Type: application/json' \
  -d '{"query":"SELECT 42 AS answer","useLegacySql":false}'
```

Exports to `gs://bucket/key` default to `./exports/bucket/key`, creating local directories as needed. Change the root with `--export-dir`, or use `--storage-emulator-host http://127.0.0.1:4443` or `STORAGE_EMULATOR_HOST` for a local GCS endpoint. The bucket must already exist on that endpoint.

Use trusted clients and SQL. Listeners are plaintext and anonymous by default. `BQ_EMULATOR_TOKEN` enables a shared bearer token. IAM is not enforced. Read the [security policy](SECURITY.md) before exposing a listener.

## Motivation

BigQuery integration tests should be fast enough to run on every change. You can point your existing client at a fresh in-memory database and run your GoogleSQL locally, without cloud credentials or query charges.

The full build lets you test an entire pipeline on one local server, including resources provisioned with [Terraform](./e2e/terraform/main.tf).

See [Known BigQuery gaps](./docs/support.md).

## Development

See [CONTRIBUTING.md](./CONTRIBUTING.md).

## Architecture

REST and Storage gRPC share a query engine. `bigquerysql` analyzes supported queries into typed operations. Unsupported forms use the compatibility translator. DuckDB executes queries and stores tables in memory or on disk.
