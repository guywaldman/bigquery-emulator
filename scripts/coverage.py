"""Measure workspace Rust source lines across tests and client E2E."""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

os.chdir(Path(__file__).resolve().parents[1])
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument(
    "--system-duckdb", action="store_true", help="link an installed DuckDB instead of building it"
)
parser.add_argument(
    "--googlesql-checkout", type=Path,
    help="also run the pinned GoogleSQL file and scalar suites with loopback-only networking",
)
args = parser.parse_args()
if args.googlesql_checkout:
    args.googlesql_checkout = args.googlesql_checkout.resolve()
    if not shutil.which("sandbox-exec"):
        parser.error("--googlesql-checkout requires sandbox-exec for loopback isolation")
target = Path("target/cov").resolve()
target.mkdir(parents=True, exist_ok=True)
host = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
tools = (
    Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    / "lib/rustlib"
    / host
    / "bin"
)
features = []
if args.system_duckdb:
    features = ["--no-default-features", "--features", "rest,grpc,storage-compression,csv,json,avro,parquet,gzip,gcs,geo,collation"]

objects = []
with tempfile.TemporaryDirectory(dir=target) as profiles:
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), LLVM_PROFILE_FILE=f"{profiles}/%p-%m.profraw")
    for command in (["test", "--workspace"], ["build"]):
        with tempfile.TemporaryFile(mode="w+") as log:
            result = subprocess.run(
                ["cargo", *command, "--locked", "--message-format=json-render-diagnostics", *features],
                env=dict(env, RUSTFLAGS="-C instrument-coverage"),
                stdout=log,
                check=False,
            )
            log.seek(0)
            for line in log:
                if not line.startswith('{"reason"'):
                    print(line, end="")
                    continue
                artifact = json.loads(line)
                if artifact.get("executable") and (artifact["profile"]["test"] or command == ["build"]):
                    objects.extend(["-object", artifact["executable"]])
            result.check_returncode()
    subprocess.run([sys.executable, "e2e/run.py", "--skip-build", "--terraform"], env=env, check=True)
    baseline_profile = target / "baseline.profdata"
    subprocess.run(
        [tools / "llvm-profdata", "merge", "-sparse", profiles, "-o", baseline_profile],
        check=True,
    )
    profile = baseline_profile
    if args.googlesql_checkout:
        with tempfile.TemporaryDirectory(dir=target) as google_profiles:
            google_env = dict(env, LLVM_PROFILE_FILE=f"{google_profiles}/%p-%m.profraw")
            isolated = ["sandbox-exec", "-f", "compliance/bigquery/loopback.sb", sys.executable]
            subprocess.run(
                [*isolated, "compliance/googlesql/functions.py", str(args.googlesql_checkout),
                 "--upstream-aliases", "--output", str(target / "functions.json")],
                env=google_env, check=True,
            )
            subprocess.run(
                [*isolated, "compliance/googlesql/files.py", str(args.googlesql_checkout),
                 "--output-dir", str(target / "googlesql")],
                env=google_env, check=True,
            )
            profile = target / "merged.profdata"
            subprocess.run(
                [tools / "llvm-profdata", "merge", "-sparse", baseline_profile,
                 google_profiles, "-o", profile], check=True,
            )

sources = [*Path("src").rglob("*.rs"), *Path("crates").glob("*/src/**/*.rs")]

def export(profile, path):
    report = [
        tools / "llvm-cov", "export", "-format=lcov", "-skip-functions",
        f"-instr-profile={profile}", *objects, "-sources", *sources,
    ]
    with path.open("w") as file:
        subprocess.run(report, stdout=file, check=True)
    lines = path.read_text().splitlines()
    found = sum(int(line[3:]) for line in lines if line.startswith("LF:"))
    hit = sum(int(line[3:]) for line in lines if line.startswith("LH:"))
    return hit, found

if args.googlesql_checkout:
    baseline_hit, baseline_found = export(baseline_profile, target / "lcov-baseline.info")
    print(f"Baseline Rust line coverage {baseline_hit}/{baseline_found} ({baseline_hit / baseline_found:.2%})")
hit, found = export(profile, target / "lcov.info")
print(f"Rust line coverage {hit}/{found} ({hit / found:.2%}), details in target/cov/lcov.info")
if args.googlesql_checkout:
    print(f"GoogleSQL suites added {hit - baseline_hit} covered lines")
if hit * 100 < found * 90:
    sys.exit("Coverage below 90%")
