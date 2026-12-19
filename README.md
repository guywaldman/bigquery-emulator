# bigquery-emulator

A local BigQuery emulator backed by DuckDB. REST listens on `http://127.0.0.1:9050/bigquery/v2/` and Storage gRPC on `127.0.0.1:9060`.

```sh
cargo run --locked --release -- --database local.duckdb
```

Omit `--database` for in-memory state. The default build compiles DuckDB from source and needs a C++ compiler.

The server exposes the vendored discovery document at `/$discovery/rest?version=v2` and `/discovery/v1/apis/bigquery/v2/rest`. For example, run `bq --api=http://127.0.0.1:9050 --project_id=demo query --use_legacy_sql=false 'SELECT 42 AS answer'` with a local test credential.

Use trusted clients and SQL. Both listeners use plaintext and accept anonymous requests by default. Set `BQ_EMULATOR_TOKEN` to require `Authorization: Bearer <token>` on both. Use a local test token. There is no OAuth verification or IAM enforcement.

Logs go to stderr at `info` by default. Set `RUST_LOG` or pass `--log-level error|warn|info|debug|trace` (which takes precedence) to control verbosity. Debug logs include request IDs, operation status and duration; trace logs include sanitized query stages. Internal REST errors include an `x-request-id` header for correlation. Set `RUST_BACKTRACE=1` and enable debug logging for panic backtraces.

```sh
docker build -t bigquery-emulator .
docker run --rm -p 127.0.0.1:9050:9050 -p 127.0.0.1:9060:9060 bigquery-emulator

docker build --build-arg FEATURES=slim -t bigquery-emulator:slim .
docker run --rm -p 127.0.0.1:9050:9050 bigquery-emulator:slim
```

## Releases

The `Release` workflow builds full and slim binaries for macOS x86_64 and arm64, Windows x86_64, and Linux x86_64 and arm64. It produces `SHA256SUMS` for the binaries and Docker archives for Linux amd64 and arm64. Run it manually from GitHub Actions to build and check artifacts without publishing. Automatic releases are opt-in. Set the repository variable `RELEASE_ENABLED` to `true` and allow GitHub Actions to create and approve pull requests in repository settings. A push to `main` lets release-please prepare a release PR. Merging it creates a draft release that is published after the assets and image manifests succeed. By default, images publish to `ghcr.io/OWNER/REPOSITORY` using the GitHub token. To use another target, set `RELEASE_IMAGE` to an untagged image name such as `docker.io/USER/IMAGE` or `REGION-docker.pkg.dev/PROJECT/REPOSITORY/IMAGE`, and set `REGISTRY_USERNAME` and `REGISTRY_PASSWORD` secrets with push access.

A release publishes multi-platform images tagged `x.y.z` and `x.y.z-slim`. Stable releases also update `latest` and `slim`. Prereleases do not update those aliases. To assemble and inspect the manifests locally from downloaded archives, install Podman and `jq`, then run in clean Podman storage.

```sh
scripts/publish-images.sh assemble 1.2.3 /path/to/artifacts
podman manifest inspect localhost/bq-release-manifest:full
podman manifest inspect localhost/bq-release-manifest:slim
```

## Supported flows

- List projects, filter datasets by label and manage tables, views and SQL scalar routines. Table and routine IAM policies support get/set with etags. Policies, dataset access and expiration are metadata only.
- Insert nested and repeated data with `tabledata.insertAll`, page through rows, run queries and manage query, load, copy and extract jobs. Loads accept multipart and resumable uploads or `gs://` objects.
- Query with typed parameters, arrays, structs, CTEs, joins, window functions and common DDL and DML including `MERGE`. Wildcard queries support `_TABLE_SUFFIX` and up to 1,000 matching tables. `CREATE TABLE` supports time and integer-range partitioning and up to four clustering columns. `CREATE TABLE AS SELECT` sorts by partition and clustering keys for DuckDB row-group pruning. Later inserts do not recluster the table.
- Inspect selected `INFORMATION_SCHEMA` columns for `TABLES`, `COLUMNS`, `SCHEMATA` and `INDEXES`.
- Storage v1 supports Arrow and Avro reads with nested field projection, filters, sampling, offsets and stream splitting. Reads support LZ4 response compression or LZ4 and ZSTD compression of Arrow buffers. Sessions that fit the shared 64 MiB snapshot budget support up to 32 parallel streams. Larger reads fall back to one stream over current data. Sampled reads require a snapshot. Write protobuf or Arrow batches to default, committed, pending or buffered streams.

The full build supports JavaScript scalar routines with BOOL, FLOAT64, STRING and array inputs, plus INT64 outputs. Libraries use local `gs://` sources. Each row runs in an isolated QuickJS runtime with a 32 MiB heap, 512 KiB stack and 100 ms limit. Batch execution is limited to one second and 2 MiB of output. Source is limited to 16 KiB and each JSON input or output to 256 KiB. Non-finite results and other types are unsupported.

Parameters include `BIGNUMERIC`, `INTERVAL` and ranges of `DATE`, `DATETIME` or `TIMESTAMP`. Exact `BIGNUMERIC` operations include `+`, `-`, `*`, `/`, `DIV`, `MOD`, safe arithmetic, rounding and `SUM`, `AVG`, `MIN` and `MAX`. Decimal aggregates support `DISTINCT` or window frames. Nested `BIGNUMERIC` aggregates and numeric ordering by `BIGNUMERIC` window keys remain unsupported. Numeric ordering outside windows is limited to simple projected identifiers. Deeply nested arithmetic involving columns can be slow to bind. Struct equality compares fields by position with SQL null semantics. JSON is not comparable. Structured `IN` lists and `BETWEEN` support explicit constructors and literals. Other complex expressions can still follow DuckDB semantics. Queries are limited to 1,024 CTEs and 512 levels of parenthesis nesting.

`TIMESTAMP(12)` values retain picosecond precision in schema-declared loads, scalar casts, and REST and Arrow reads. Timestamp arithmetic on these values is not yet supported.

Discovery lists the full upstream API. Dataset undelete and models are unsupported. Row access policies are stored as metadata and do not restrict reads. IAM permission checks return requested permissions for existing tables and routines without evaluating policies. Service account lookup returns a synthetic address under `emulator.invalid`. Adding a repeated field inside an existing record is unsupported.

Tables created without a schema are stored as metadata until their schema is supplied or a load materializes it. Listing their rows returns an empty result; SQL queries against them are unsupported until materialization.

External table metadata supports explicit schemas and Avro or Parquet reference-file schema detection. Reading or querying external tables is not supported.

Storage historical reads use an in-memory cache of successful append-job snapshots for tables with at most 1,024 rows and 128 fields. The cache holds at most 64 versions and 16 MiB, evicting the oldest versions. Reads outside retained intervals, during writes, or after restart return an unavailable error. Untracked writes invalidate the affected table; SQL mutations whose target cannot be determined invalidate all cached history. Historical row restrictions are not supported. Ingestion-time load partitions are tracked durably for Storage row restrictions on `_PARTITIONTIME` and `_PARTITIONDATE`, with at most 10,000 spans per table. Untracked mutations invalidate partition metadata and subsequent partition-filtered reads fail closed. Partition-scoped `WRITE_TRUNCATE` is unsupported.

Query jobs support cancellation and `jobTimeoutMs` up to 48 hours. `timeoutMs` limits how long a query request waits; unfinished jobs remain available for polling. Other job types run synchronously and cannot be cancelled. Dry runs validate a single query or DML statement. SELECT dry-run byte counts approximate DuckDB scan cardinalities using fixed column widths; other statements report zero. The in-memory job cache holds up to 1,024 jobs or 64 MiB. SELECT results without a destination are available through REST and Storage Read until their job is deleted or evicted. These temporary tables support top-level field selection and sampling. Row restrictions require a physical table. Queries with explicit destinations have a 10 MiB JSON limit. Loads are limited to 64 MiB and 100,000 rows.

SELECT jobs with `useQueryCache=false` report local plan and byte estimates based on DuckDB cardinalities and output widths. Stage times span the measured query duration, intermediate bytes estimate shuffle, and elapsed time estimates slot-ms. Billed bytes are estimated and do not represent a cloud charge. Estimates may be omitted when planning fails.

Query-result caching reuses retained job snapshots for a conservative subset of deterministic, table-free SELECTs. Queries that reference tables, sessions, volatile functions or unrecognized functions execute normally.

Sessions retain a project-scoped connection for one hour of inactivity, with a limit of 128 sessions. Temporary typed `CREATE TABLE AS SELECT` runs atomically within the session.

## Indexes and geography

`CREATE SEARCH INDEX ix ON dataset.items (id)` creates a DuckDB adaptive radix tree index for selective lookups. Use `DROP SEARCH INDEX ix ON dataset.items` to remove it. Full-text search, analyzers and `ALL COLUMNS` are unsupported.

```sh
cargo run --release --locked -p bq-engine --features bundled --example index_bench
```

The `geo` feature preserves `GEOGRAPHY` types through expressions and new table columns, with WKT, WKB and GeoJSON conversion. It supports geometry inspection, spherical line length and polygon area, point distances, and point operations. Polygon–point predicates use planar edges; antimeridian-crossing polygons and general geometry set operations are unsupported. Overlapping geometry components are not normalized. Existing VARCHAR-backed geography columns remain readable. Point aggregates materialize each input group and reject more than one million input values or points, or 64 MiB of serialized input.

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

Avro encoding supports booleans, integers, floats, decimals, strings, arrays and records. Use Parquet for dates and timestamps. Storage Arrow and Parquet use Decimal256(76, 38) and reject BIGNUMERIC values requiring a 77th digit. Avro, JSON and CSV preserve the full range.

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

The default `full` preset enables all API and export features. The `slim` preset includes bundled DuckDB, REST, scripting and CSV and newline-delimited JSON exports with optional gzip compression. It maps `gs://` paths to local files and excludes Storage gRPC, GCS endpoints, Avro, Parquet, geography and collation.

```sh
cargo build --locked --profile dist
cargo build --locked --profile dist --no-default-features --features slim
```

Both commands write `target/dist/bigquery-emulator`. Select a custom subset with `--no-default-features --features bundled,rest,csv,gzip`. Available features are `bundled`, `rest`, `grpc`, `storage-compression`, `csv`, `json`, `avro`, `parquet`, `gzip`, `gcs`, `geo` and `collation`. For dynamic linking, omit `bundled` from your feature list and point `DUCKDB_LIB_DIR` and `DUCKDB_INCLUDE_DIR` at DuckDB 2.0.0.

HLL initialization supports INT64, STRING, and BYTES; NUMERIC and BIGNUMERIC are not supported. STRING and BYTES sketches share a type marker, so the emulator cannot reject merges between them. Some legacy sketches serialize differently after merging.

KLL sketches created by the emulator use a tagged local DataSketches format and cannot be consumed by BigQuery. BigQuery INT64 and FLOAT64 sketches can be extracted or merged with local sketches. Merged output uses the local format. Local initialization accepts precision 1–100,000 and weighted inputs, but caps sketch size above precision 20,993. Its precision mapping uses a 99% rank-error estimate, versus BigQuery’s 99.999% guarantee. Merge accuracy and binary interoperability have not been validated against BigQuery. Serialized inputs are limited to 2 MiB.

`GENERATE_ARRAY` limits each result to 1,048,576 elements and generated values in one execution batch to 2,097,152 elements. Exact numeric generation also limits each batch to 128 MiB.

Nonbinary collation requires the `collation` feature and an ICU library at runtime. The loader searches standard system library paths on Linux and Homebrew or system paths on macOS. Other platforms and installations without ICU report collation as unavailable.

```sh
cargo test --locked --workspace
python3 e2e/run.py
```

The SDK suite starts isolated servers and runs [Python](e2e/python.py), [Go](e2e/go/e2e_test.go) and [Rust](e2e/rust/src/main.rs) clients. It requires uv, Go and Cargo. With Terraform on PATH, use `python3 e2e/run.py --terraform` to also test create, update, no-change plans and destroy against a token-protected endpoint.

With the `bq` CLI installed, run `python3 e2e/cli.py` after building to check CSV autodetection, views, query errors and randomized queries.

The suite includes interrupted uploads, stream retries, crash recovery and a short concurrent workload. Use `python3 e2e/run.py --heavy` for 500,000 rows with eight workers. To tune the workload against a running local server, run `python3 e2e/stress.py --help`.

With Terraform and `rustup component add llvm-tools-preview`, run `python3 scripts/coverage.py` to combine workspace and E2E coverage. It writes `target/cov/lcov.info` and checks 90% line coverage of Rust sources under `src` and `crates/*/src`. Pass `--system-duckdb` for dynamic linking. To include the pinned GoogleSQL scalar and file suites, pass `--googlesql-checkout /path/to/googlesql`. This requires macOS `sandbox-exec` and writes the baseline separately to `target/cov/lcov-baseline.info`.

Compare Docker images using the first as the baseline. The benchmark checks results and records request latency, PID 1 RSS and cgroup v2 memory. Add `--join` for a full self-join, `--types` for exact decimal and nested struct queries, or `--layout` for table creation and selective scans. Each image needs `cat` and must serve project `e2e` on port 9050 or the port given by `--port label=port`.

```sh
python3 scripts/benchmark.py --image 'baseline=your-image --project=e2e' \
  --image candidate=bigquery-emulator --output target/bench.json
```

Run `scripts/sync-apis.sh` to refresh the [REST discovery document](https://bigquery.googleapis.com/$discovery/rest?version=v2) and [Storage v1 protos](https://github.com/googleapis/googleapis/tree/master/google/cloud/bigquery/storage/v1). Cargo generates REST route metadata and gRPC bindings from the vendored files.
