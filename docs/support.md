# Feature support

The emulator implements a subset of BigQuery. API discovery includes methods that are not implemented, and supported features may differ from BigQuery in behavior or limits.

| Area | Supported | Unsupported or limited |
| --- | --- | --- |
| REST API | Projects, datasets, tables, views, routines, row insertion and query, load, copy and extract jobs | Dataset undelete and models |
| Storage API | Storage Read and Write over gRPC with Arrow and Avro reads and protobuf and Arrow writes in the full build | Historical reads use retained in-memory snapshots |
| GoogleSQL | Parameters, arrays, structs, joins, CTEs, windows, scripts, sessions, `MERGE` and wildcard tables with `_TABLE_SUFFIX` | Persistent DDL with script variables or transactions is unsupported. Wildcards match at most 1,000 tables |
| Property graphs | Graph DDL, node and fixed multi-hop matching, repeated node variables, single and anchored optional matches, filters and basic projections | Reused edge variables, optional match chains, dynamic labels, graph element values and most GQL pipeline operations are unsupported |
| Security | IAM and row access policy metadata | Policies do not enforce access and permission checks do not evaluate them |
| External tables | Metadata and some schema detection | Reading or querying external tables |
| Table layout | Time and integer-range partitioning and up to four clustering columns | Partition-scoped `WRITE_TRUNCATE` |
| Search indexes | Selective lookup indexes | Full-text search, analyzers and `ALL COLUMNS` |
| Geography | Point construction and distance, geometry inspection, spherical length and area in the full build | General geometry set operations and antimeridian-crossing polygon predicates |
| Collation | Nonbinary collation in the full build | Requires an available ICU library |
| JavaScript routines | Scalar routines in the full build with BOOL, FLOAT64, STRING and array inputs, plus INT64 outputs | 100 ms per row and 32 MiB runtime memory limit |

The [Terraform example](../e2e/terraform/main.tf) configures the Google provider with a custom endpoint. Set its endpoint to `http://127.0.0.1:9050/bigquery/v2/`, including the trailing slash.

## Builds

| Capability | Full (default) | Slim |
| --- | --- | --- |
| REST, scripting, CSV and newline-delimited JSON | Yes | Yes |
| GZIP for CSV and JSON | Yes | Yes |
| Storage gRPC, Avro and Parquet | Yes | No |
| Local GCS endpoint integration | Yes | No |
| Geography, nonbinary collation and JavaScript routines | Yes | No |

## Loads and exports

Load jobs read CSV, newline-delimited JSON, Avro and Parquet from uploads or `gs://` objects, subject to build features. SQL `EXPORT DATA` and extract jobs write the formats below.

By default, `gs://bucket/key` maps to the local path `./exports/bucket/key`. Use `--export-dir` to change the root. In the full build, use `--storage-emulator-host http://127.0.0.1:4443` or set `STORAGE_EMULATOR_HOST` to select a local GCS endpoint. The GCS bucket must already exist. Wildcard exports produce one shard numbered `000000000000`.

| Export format | Optional compression |
| --- | --- |
| CSV, newline-delimited JSON | GZIP |
| Avro | DEFLATE, SNAPPY |
| Parquet | SNAPPY, GZIP, ZSTD |

Avro exports DATETIME as a string. Parquet and Storage Arrow reject BIGNUMERIC values requiring a 77th digit.

```sql
EXPORT DATA OPTIONS(
  uri='gs://reports/totals-*.parquet', format='PARQUET', compression='ZSTD'
) AS SELECT 42 AS total;
```

## Limits

- Loads are limited to 64 MiB and 100,000 rows. Explicit query destinations have a 10 MiB JSON limit.
- Query jobs support cancellation and `jobTimeoutMs` up to 48 hours. `timeoutMs` controls how long the client waits for a response. Other job types cannot be cancelled.
- Temporary query results and historical snapshots are retained in bounded in-memory caches and can be evicted. Historical reads are unavailable after restart.
- Queries are limited to 1,024 CTEs and 512 levels of parenthesis nesting. `GENERATE_ARRAY` is limited to 1,048,576 elements per result.
- `TIMESTAMP(12)` retains picosecond precision in supported loads, casts and reads, but timestamp arithmetic at that precision is unsupported.
- HLL and KLL sketches have compatibility limitations. Emulator-created KLL sketches cannot be consumed by BigQuery, and merge accuracy and binary interoperability have not been validated.
