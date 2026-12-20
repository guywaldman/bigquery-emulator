# bigquery-emulator

Run BigQuery-style queries and test client integrations locally with REST and Storage gRPC APIs. The emulator implements a subset of BigQuery. See [feature support](docs/support.md) for coverage and limitations.

## Install

### Source

Install Rust, Cargo and a C++ compiler, then run

```sh
cargo run --locked --release
```

Release packages and images become available after the first stable release.

### Homebrew

Install the full build on Linux and macOS from the [Homebrew tap](https://github.com/guywaldman/homebrew-tap).

```sh
brew install guywaldman/tap/bigquery-emulator
```

### Installer

On Linux and macOS, install the full build to `~/.local/bin` with checksum verification.

```sh
curl -fsSL https://github.com/guywaldman/bigquery-emulator/releases/latest/download/install.sh | sh
```

For the slim build, append `-s -- slim` to `sh`. Add `~/.local/bin` to your `PATH` if needed.

### Archives

[Release archives and checksums](https://github.com/guywaldman/bigquery-emulator/releases/latest) include full and slim builds for Linux and macOS on x86-64 and ARM64, and Windows on x86-64. Verify downloads with `SHA256SUMS`.

### Docker

Run the full image with loopback port bindings.

```sh
docker run --rm -p 127.0.0.1:9050:9050 -p 127.0.0.1:9060:9060 ghcr.io/guywaldman/bigquery-emulator:latest
```

Use `ghcr.io/guywaldman/bigquery-emulator:slim` for REST without Storage gRPC.
To build locally, run `docker build -t bigquery-emulator .` and use that image name.

## Run a query

Start `bigquery-emulator` after installation. State is in memory by default. Use `bigquery-emulator --database local.db` to persist it. The source command accepts the same options after `--`.

REST listens at `http://127.0.0.1:9050/bigquery/v2/` and Storage gRPC at `127.0.0.1:9060` in the full build.

```sh
curl -sS http://127.0.0.1:9050/bigquery/v2/projects/demo/queries \
  -H 'Content-Type: application/json' \
  -d '{"query":"SELECT 42 AS answer","useLegacySql":false}'
```

Use trusted clients and SQL. Listeners are plaintext and anonymous by default. `BQ_EMULATOR_TOKEN` enables a shared bearer token. IAM is not enforced. Read the [security policy](SECURITY.md) before exposing a listener.

## Development

Run `cargo test --locked --workspace` for Rust tests and `python3 e2e/run.py` for SDK tests. The latter requires uv, Go and Cargo. See the [GoogleSQL](compliance/googlesql/README.md) and [BigQuery and Storage](compliance/bigquery/README.md) compliance suites and [release setup](docs/releasing.md).

## Architecture

REST and Storage gRPC share a query engine. The `googlesql` crate translates queries for DuckDB, which executes them and stores tables in memory or on disk.
