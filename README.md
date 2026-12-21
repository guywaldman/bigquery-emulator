# bigquery-emulator

A local BigQuery emulator for development and testing. The goal is fast queries and full BigQuery compatibility.

Binaries and Docker images will be available with the first stable release. Until then, [build from source](#build-from-source).

The slim build includes REST, scripts, CSV and NDJSON with gzip. The default full build includes everything in slim plus Storage gRPC, Avro, Parquet, GCS, geography, collation and JavaScript support. See the [support overview](./docs/support.md) for details.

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

## Run a query

After installing a binary, start it with `bigquery-emulator`. The `docker run` and `cargo run` commands above already start the server. State is in memory by default. Use `bigquery-emulator --database local.db` to persist it. The source command accepts the same options after `--`.

REST listens at `http://127.0.0.1:9050/bigquery/v2/` and Storage gRPC at `127.0.0.1:9060` in the full build.

```sh
curl -sS http://127.0.0.1:9050/bigquery/v2/projects/demo/queries \
  -H 'Content-Type: application/json' \
  -d '{"query":"SELECT 42 AS answer","useLegacySql":false}'
```

Use trusted clients and SQL. Listeners are plaintext and anonymous by default. `BQ_EMULATOR_TOKEN` enables a shared bearer token. IAM is not enforced. Read the [security policy](SECURITY.md) before exposing a listener.

## Development

See [CONTRIBUTING.md](./CONTRIBUTING.md).

## Architecture

REST and Storage gRPC share a query engine. `bigquerysql` analyzes supported queries into typed operations. Unsupported forms use the compatibility translator. DuckDB executes queries and stores tables in memory or on disk.
