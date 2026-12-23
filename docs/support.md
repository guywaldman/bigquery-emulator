# Known BigQuery gaps

| Area | Gaps and limits |
| --- | --- |
| APIs | No dataset undelete or BigQuery ML. Discovery includes stubs. |
| Security | No IAM or row policy enforcement. |
| SQL | SQL-only procedures. Partial script DDL and GQL. Quantified paths ≤6 hops. |
| External tables | SQL creation requires `gs://` and an explicit schema. |
| Materialized views | Bounded cache, live fallback, no incremental refresh. |
| Search | Full-text queries scan rows. |
| Jobs | Query-only cancellation. Destination results ≤10 MiB JSON. |
| Loads | ≤64 MiB and ≤100,000 rows. No ORC. |
| Exports | One shard. No 77-digit `BIGNUMERIC` in Parquet or Storage Arrow. |
| Geography | Limited set operations and antimeridian support. |
| Time travel | ≤1,024 rows per snapshot. Restarts and untracked writes clear history. |
| Sketches | Local KLL format. HLL interoperability unverified. |
| JavaScript | Limited argument types, 100 ms per row, 32 MiB. |
