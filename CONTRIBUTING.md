# Contributing

Install Rust with [rustup](https://rustup.rs/) (the repository pins Rust 1.100.1), a C++ compiler and [uv](https://docs.astral.sh/uv/). uv sets up Python and the project environment automatically.

## Tests

Run every suite from the repository root.

```sh
uv run --locked test.py --fixtures
```

The full run requires macOS `sandbox-exec`, Go 1.25+, the `bq` CLI and Terraform. `--fixtures` downloads public samples. Omitting it leaves dataset-dependent failures. Reports are written under `target/compliance`.

| Command | Suite and extra tools |
| --- | --- |
| `uv run --locked test.py rust` | Rust workspace |
| `uv run --locked test.py e2e` | Python, Go and Rust SDKs, chaos and stress (Go 1.25+) |
| `uv run --locked test.py cli` | CLI (`bq`) |
| `uv run --locked test.py terraform` | Terraform |
| `uv run --locked test.py compliance --fixtures` | All compliance suites |
| `uv run --locked test.py googlesql` | Scalar, REST and adapter |
| `uv run --locked test.py googlesql-tests` | GoogleSQL harness unit tests |
| `uv run --locked test.py scalar` | GoogleSQL scalar |
| `uv run --locked test.py rest` | GoogleSQL REST |
| `uv run --locked test.py adapter` | GoogleSQL adapter |
| `uv run --locked test.py bigquery --fixtures` | BigQuery |
| `uv run --locked test.py storage --fixtures` | Storage |
| `uv run --locked test.py reconnect --fixtures` | Full Storage suite with an injected fault |

For a faster Rust unit-only run, use `cargo test --locked --workspace --lib --bins`. Run individual grouped tests with `cargo test --locked --workspace <name-filter>`. Where automatic discovery is disabled, add integration tests as modules in the grouped test targets.

BigQuery and Storage suites require macOS `sandbox-exec`. The runner prepares pinned upstream checkouts and an isolated SDK environment.

For coverage, install Rust’s `llvm-tools-preview` component, Go and Terraform, then run `uv run --locked scripts/coverage.py`.

See the [GoogleSQL](compliance/googlesql/README.md) and [BigQuery and Storage](compliance/bigquery/README.md) notes for compliance limitations.

## Issues and pull requests

Include a minimal reproduction and expected and actual behavior in bug reports. Describe behavior changes and checks in pull requests. Use Conventional Commits. See [support](docs/support.md), [releasing](docs/releasing.md) and the [security policy](SECURITY.md).
