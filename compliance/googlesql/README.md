# GoogleSQL compliance

See [Contributing](../../CONTRIBUTING.md) for test commands. Reports are written under `target/compliance`, with file results in `final-report.json`.

The runners cover subsets of upstream cases without all driver semantics or feature gates. Unsupported cases remain unverified. REST follows BigQuery result rules, while the adapter preserves NULL arrays and elements. Keep their results separate.

For a separate exploratory run, `files.py ... --mapped-proto-fixtures` maps eligible explicitly populated protobuf fixtures to records and reports their cases under `adapted_` categories. This does not test protobuf semantics or change default scoring.
