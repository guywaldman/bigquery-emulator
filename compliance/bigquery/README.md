# BigQuery and Storage compliance

See [Contributing](../../CONTRIBUTING.md) for test commands. `test_flaky_connection` fails in `storage` and needs `reconnect`, which injects a disconnect after ten writes.

Optional public fixtures are partial samples or substitutes from Google, NOAA, Census, Citi Bike, OpenIntro, Hugging Face and other sources. The Ethereum dataset is GPL-3.0. See the [fixture fetcher](fetch_fixtures.py) and [Ethereum fetcher](fetch_ethereum.py) for source links and provenance.
