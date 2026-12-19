# Google BigQuery Python system tests

The suite is pinned to `googleapis/google-cloud-python` revision
`d5b2d83c7f7401c01184ee3498a842055424bc33`. It tests an isolated local
emulator; upstream assertions and test selection are unchanged. Google Cloud
resources and datasets not present locally can cause failures.

Prepare outside the test sandbox (network access is needed only here):

```sh
git clone https://github.com/googleapis/google-cloud-python.git /tmp/google-cloud-python
git -C /tmp/google-cloud-python checkout d5b2d83c7f7401c01184ee3498a842055424bc33
uv venv /tmp/bq-compliance-venv
uv pip install --python /tmp/bq-compliance-venv/bin/python pytest pytest-xdist pytest-timeout psutil pycountry fastavro google-cloud-testutils google-cloud-storage google-cloud-datacatalog google-cloud-resource-manager '/tmp/google-cloud-python/packages/google-cloud-bigquery[all]' '/tmp/google-cloud-python/packages/google-cloud-bigquery-storage'
```

Build the emulator, then run on macOS:

```sh
BQ_COMPLIANCE_SANDBOX=1 sandbox-exec -f compliance/bigquery/loopback.sb /tmp/bq-compliance-venv/bin/python compliance/bigquery/run.py /tmp/google-cloud-python --output /tmp/bq-compliance-results
```

The sandbox covers both server and tests and denies outbound connections except
loopback. The harness uses anonymous credentials and redirects BigQuery REST and
Storage Read gRPC to the server. Each test has an eight-second timeout. Results
are written to `pytest.log` and `results.xml`; `server.log` captures stderr after
startup. pytest may report both a test failure and a teardown error for one test,
so count unique testcase IDs when calculating pass rates.

For the Storage suite, add `--suite storage` and use a separate output directory.
Pass `--fixtures /path/to/fixture-data` to seed the locally supplied public
fixtures before either suite. See [FIXTURES.md](FIXTURES.md) for sources and fetch instructions. No
fixture download is performed during the sandboxed run.

The runner starts an ephemeral loopback bucket service sharing the emulator's
temporary object directory. It supports bucket creation and deletion and object
upload, listing, download, and deletion; single uploads are limited to 64 MiB.
The harness also runs local in-memory Resource Manager and Data Catalog tag services for the operations used by this suite. BigQuery metadata is handled by the emulator.

```sh
BQ_COMPLIANCE_SANDBOX=1 sandbox-exec -f compliance/bigquery/loopback.sb /tmp/bq-compliance-venv/bin/python compliance/bigquery/run.py /tmp/google-cloud-python --fixtures /path/to/fixture-data --output /tmp/bq-compliance-results
BQ_COMPLIANCE_SANDBOX=1 sandbox-exec -f compliance/bigquery/loopback.sb /tmp/bq-compliance-venv/bin/python compliance/bigquery/run.py /tmp/google-cloud-python --suite storage --fixtures /path/to/fixture-data --output /tmp/bq-storage-results
```

Count unique outcomes, including tests with both a failure and a teardown error:

```sh
python3 compliance/bigquery/count.py /tmp/bq-compliance-results/results.xml
```

For the upstream reconnect test, run a separate Storage report with
`--abort-append-after 10`. This opt-in loopback gRPC proxy forwards writes to
the real emulator and aborts each append stream on its eleventh request. Keep
the default report as well, since it represents ordinary server behavior.

Uncached SELECT jobs report approximate local plan and byte statistics. See the repository README for their meaning.
