# GoogleSQL compliance experiments

The source is pinned to GoogleSQL commit `0a80a3b976a6e2e3f892ed615e63ee9c72ea8a3e`:

```sh
git clone https://github.com/google/googlesql.git /tmp/googlesql
git -C /tmp/googlesql checkout 0a80a3b976a6e2e3f892ed615e63ee9c72ea8a3e
```

The file runner uses the pinned driver's `America/Los_Angeles` default time zone and honors subsequent `default_time_zone` directives. This is a per-request setting; it does not change the server's default.

Build the emulator first, then run from the repository root:

```sh
python3 compliance/googlesql/functions.py /tmp/googlesql --output /tmp/functions.json
python3 compliance/googlesql/functions.py /tmp/googlesql --upstream-aliases --output /tmp/functions-upstream.json
python3 compliance/googlesql/functions.py /tmp/googlesql --output /tmp/functions-legacy.json --legacy-bytes
python3 compliance/googlesql/files.py /tmp/googlesql --output-dir /tmp/googlesql-results
```

The default file run uses BigQuery REST result rules, including rejection of NULL array elements. To measure general GoogleSQL results separately, build the local adapter and run the same file runner:

```sh
cargo build -p bq-rest --example googlesql_compliance --features collation,geo,bq-engine/bundled
python3 compliance/googlesql/files.py /tmp/googlesql --output-dir /tmp/googlesql-engine-results --server-binary target/debug/examples/googlesql_compliance
```

The adapter uses the same REST routes and fixture setup, but allows NULL array elements in final results. Ambiguous array parameter setups remain in the denominator and are reported separately. Typed NULL-array expectations are checked with a row-preserving derived-table probe that verifies nullness and the full element schema.

Both function runs use the same extracted cases; `--legacy-bytes` reproduces the original baseline's literal encoding. The default encodes non-ASCII bytes as escapes. The extractor supports a subset of C++ scalar test cases; it does not represent the entire upstream suite. Some upstream test names are internal driver names rather than SQL function names. Results include each extracted case and its outcome.

`functions.py --upstream-aliases` optionally maps `lpad_string`, `lpad_bytes`, `rpad_string`, and `rpad_bytes` to the SQL `LPAD` and `RPAD` overloads. Case IDs, arguments, and expected results remain unchanged. These testlib names dispatch to the corresponding UTF-8 and bytes implementations in `googlesql/public/functions/string_test.cc` (the `PaddingTest`), while `googlesql/public/builtin_function.proto` defines the SQL overloads. Keep this report separate from the unchanged legacy baseline.

The file runner uses a disposable in-memory server and scalar parameter setup. It compares supported nested scalar, ARRAY, STRUCT, and JSON results, including declared field types and explicitly aliased field names. MAP and VECTOR goldens are compared against the emulator's tagged RECORD representations, with schema and contents checked; these passes are flagged `mapped_map_type` or `mapped_vector_type` and do not establish native type interoperability. For supported DML goldens it checks the affected-row count, the complete resulting table, and any returned rows, including column names and types. It retrieves paginated results up to 10,000 rows. For top-level NULL arrays, it compares the original response and checks each row's nullness and element type using a derived-table projection. Nested NULL arrays, conditional expectations, unsupported logical types, and incomplete responses remain unverified. Nondeterministic goldens are compared exactly and flagged; cases that use narrow numeric type mappings are also flagged. A failed setup is attributed only when a referenced fixture name can be identified, or an unnamed setup might affect a table query; this attribution is heuristic. Files containing temporary function declarations use an isolated session. After a potentially mutating test, the runner creates a fresh dataset and session and replays the preceding fixture statements before the next case. Other upstream driver semantics are not reproduced, so these results are not equivalent to the upstream driver. Use repeated `--file NAME.test` arguments to select files and report their scope separately.

For `--upstream-aliases`, the padding testlib's `TestStringFunction<std::string>` expects a C++ byte string even for its BYTES helpers. The report preserves that original STRING expectation and requires a BYTES SQL result whose decoded bytes exactly equal the UTF-8 representation of the expected C++ string. Other results retain strict SQL type comparison.

Feature gates are not enforced. A passing result is evidence for the extracted case, not a claim of full upstream compliance.

Expected division-by-zero, array index, strict ARRAY_ZIP length, NULL STRING_AGG separator, JSON integer input type and ASSERT_ROWS_MODIFIED errors count as passes only when the upstream out-of-range reason and the API's sanitized error message match. Array index and row-count checks also require the same numbers. These passes are separately flagged as `verified_error_reason`. Other expected errors remain unverified.

The internal-only `regexp_match` builtin is adapted to `REGEXP_CONTAINS` with absolute start/end anchors in `--upstream-aliases`. Its upstream testlib vectors specify full-match behavior and the builtin is marked unavailable for external SQL use. Arguments and expected booleans are unchanged.

Binary `starts_with_collator`, `ends_with_collator`, and `strpos_with_collator` vectors map to their corresponding SQL functions with binary semantics. Their first testlib argument selects the binary collator.

`repeat` BYTES vectors use the same C++ `TestStringFunction<std::string>` byte comparison as padding. The emulator supports the primitive idempotent `from_proto` and INT64 `bit_cast_to_int64` overloads. Proto-wrapper, unsigned, and BYTES bit-cast overloads remain unsupported.

The `und:ci`, `sk`, and `sk:ci` affix, replacement and SPLIT vectors use SQL `COLLATE` and ICU StringSearch. These require the `collation` feature and a system ICU library.

`ARRAY_FIRST_N`, `ARRAY_IS_DISTINCT` and the scalar-value overloads of `ARRAY_FIND`, `ARRAY_FIND_ALL`, `ARRAY_OFFSET` and `ARRAY_OFFSETS` cover GoogleSQL compatibility cases. They are not listed in BigQuery's public array-function reference.
