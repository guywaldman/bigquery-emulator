# GoogleSQL compliance experiments

The source is pinned to GoogleSQL commit `0a80a3b976a6e2e3f892ed615e63ee9c72ea8a3e`:

```sh
git clone https://github.com/google/googlesql.git /tmp/googlesql
git -C /tmp/googlesql checkout 0a80a3b976a6e2e3f892ed615e63ee9c72ea8a3e
```

Build the emulator first, then run from the repository root:

```sh
python3 compliance/googlesql/functions.py /tmp/googlesql --output /tmp/functions.json
python3 compliance/googlesql/functions.py /tmp/googlesql --output /tmp/functions-legacy.json --legacy-bytes
python3 compliance/googlesql/files.py /tmp/googlesql --output-dir /tmp/googlesql-results
```

Both function runs use the same extracted cases; `--legacy-bytes` reproduces the original baseline's literal encoding. The default encodes non-ASCII bytes as escapes. The extractor supports a subset of C++ scalar test cases; it does not represent the entire upstream suite. Some upstream test names are internal driver names rather than SQL function names. Results include each extracted case and its outcome.

The file runner attempts fixture setup per file and executes cases in a disposable in-memory server. It handles scalar parameter expressions and compares a subset of primitive results. Other outcomes are reported as unverified or skipped. Feature gates and all upstream driver semantics are not reproduced; failed setup and DML state can affect later cases. A passing result is therefore evidence for the extracted case, not a claim of full upstream compliance.

`functions.py --upstream-aliases` optionally maps `lpad_string`, `lpad_bytes`, `rpad_string`, and `rpad_bytes` to the SQL `LPAD` and `RPAD` overloads. Case IDs, arguments, and expected results remain unchanged. These testlib names dispatch to the corresponding UTF-8 and bytes implementations in `googlesql/public/functions/string_test.cc` (the `PaddingTest`), while `googlesql/public/builtin_function.proto` defines the SQL overloads. Keep this report separate from the unchanged legacy baseline.

The file verifier compares supported nested scalar, ARRAY, and STRUCT results, including declared field types and explicitly aliased field names. It retrieves paginated results up to 10,000 rows. Null arrays, conditional expectations, unsupported logical types, and incomplete responses remain unverified. Nondeterministic goldens are compared exactly and flagged; cases that use narrow numeric type mappings are also flagged. A failed setup is attributed only when a referenced fixture name can be identified, or an unnamed setup might affect a table query; this attribution is heuristic. After a potentially mutating test, the runner creates a fresh dataset and replays the preceding fixture statements before the next case. Session state and other upstream driver semantics are not reproduced, so these results are not equivalent to the upstream driver.
