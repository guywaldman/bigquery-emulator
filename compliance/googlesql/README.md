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
